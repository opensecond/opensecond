//! The inbound MCP gateway (ADR 0046 Section 3, item 4): outside AI clients (a desktop
//! assistant, an editor, a chat app) call the connection tools at `/mcp/external`.
//!
//! A caller is one of:
//!
//! - a **client grant** the owner made in Connections (`POST /api/connections/inbound`): a
//!   random client credential, shown once, whose SHA-256 alone is kept, bound to the Spaces and
//!   scopes chosen for it, revocable at once;
//! - an **account token**: a JWT the account's authorization server (ADR 0007) issued for
//!   exactly this resource. Its issuer, signing key from the issuer's JWKS, expiry and
//!   audience are all checked; a token for any other audience is refused. It acts in the
//!   Personal Space only, with the scopes it carries.
//!
//! The server publishes RFC 9728 protected-resource metadata naming that authorization server,
//! and answers a missing or refused token with `401` and a `WWW-Authenticate` header that
//! points at it.
//!
//! Every tool call then goes through the one gate ([`super::ConnectionService::admit`]): the
//! caller's Spaces and scopes are checked there, before the connection's own Space binding and
//! policy, and each ledger row names the client in `inbound_client`.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::host::{InboundClient, LedgerEntry, NewInboundClient};
use base64::Engine as _;
use jsonwebtoken::jwk::{AlgorithmParameters, JwkSet, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use opensecond_api::inbound::{
    DEFAULT_SCOPES, InboundClientCreate, InboundClientCreated, InboundClientView,
    InboundClientsPage, InboundMemoryConfig, MCP_EXTERNAL, PROTECTED_RESOURCE_MCP,
    ProtectedResourceMetadata, SCOPE_MEMORY_READ, SCOPE_MEMORY_WRITE, SCOPE_READ, SCOPE_TOOLS,
    SCOPES,
};
use opensecond_capability::PayloadDigest;
use opensecond_core::memory::external::ExternalMemorySettings;
use opensecond_core::{RandomSource, SpaceId};
use serde::Deserialize;
use serde_json::Value;

use super::gate::GateCall;
use super::{Admission, ConnectionError, ConnectionService, Pass};
use opensecond_plugin_sdk::timestamp_to_api;

/// How old the issuer's keys may get before they are fetched again.
const KEYS_REFRESH: Duration = Duration::from_secs(3_600);
/// The least time between two fetches of the issuer's keys, so made-up key ids can't make the
/// server flood the issuer.
const KEYS_RETRY: Duration = Duration::from_secs(60);
/// How long one fetch from the issuer may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
/// The most of the issuer's discovery document or key set that is read.
const FETCH_LIMIT: usize = 256 * 1024;
/// Marker distinguishing a client grant credential from an issuer JWT.
const TOKEN_PREFIX: &str = "osmcp_";

/// The account's authorization server, whose tokens `/mcp/external` takes.
#[derive(Clone, Debug)]
pub struct InboundIssuer {
    /// Its issuer URL, as its tokens' `iss` says it.
    pub issuer: String,
    /// Where its signing keys come from.
    pub keys: InboundKeys,
}

/// Where the issuer's signing keys come from.
#[derive(Clone, Debug)]
pub enum InboundKeys {
    /// Its OIDC discovery document's `jwks_uri`, fetched and cached.
    Discover,
    /// This set, as it is (a deployment that pins them, and tests).
    Fixed(JwkSet),
}

/// Why a caller of `/mcp/external` was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboundRefusal {
    /// No bearer token.
    Missing,
    /// A token the server doesn't take: unknown, revoked, expired, for another audience, or
    /// invalidly signed. The words are for the header's `error_description`.
    Invalid(String),
    /// A valid token that grants none of the gateway's scopes.
    InsufficientScope,
}

/// Who is calling `/mcp/external`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundCaller {
    /// Its public id, as ledger rows name it (`ic_…` for a grant, `oauth:…` for an account
    /// token).
    pub client_id: String,
    /// The Spaces it may act in, the first its default.
    pub spaces: Vec<SpaceId>,
    /// What it may do.
    pub scopes: Vec<String>,
}

impl InboundCaller {
    /// The Space a call acts in: the one its `space` argument names, else the caller's first.
    #[must_use]
    pub fn space_of(&self, args: &Value) -> SpaceId {
        args.get("space")
            .and_then(Value::as_i64)
            .map_or_else(|| self.default_space(), SpaceId::new)
    }

    /// Its first Space.
    #[must_use]
    pub fn default_space(&self) -> SpaceId {
        self.spaces.first().copied().unwrap_or(SpaceId::PERSONAL)
    }

    /// Whether this caller holds `scope`.
    #[must_use]
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }

    /// Whether this caller holds either connection tool scope (`mcp:read` or `mcp:tools`).
    #[must_use]
    pub fn has_connection_scope(&self) -> bool {
        self.has_scope(SCOPE_READ) || self.has_scope(SCOPE_TOOLS)
    }

    /// Binds a gated call to this caller: its Space, its agent id, and the caller's limits,
    /// which the gate checks.
    pub fn scope_call(&self, args: &Value, call: &mut GateCall) {
        call.space = self.space_of(args);
        call.scope = None;
        call.task = None;
        call.agent = format!("inbound:{}", self.client_id);
        call.inbound = Some(InboundGate {
            client_id: self.client_id.clone(),
            spaces: self.spaces.clone(),
            may_read: self.has_connection_scope(),
            may_change: self.has_scope(SCOPE_TOOLS),
        });
    }
}

/// What the gate checks for an inbound call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundGate {
    /// The client, for the ledger's `inbound_client`.
    pub client_id: String,
    /// The Spaces it may act in.
    pub spaces: Vec<SpaceId>,
    /// It holds `mcp:read` or `mcp:tools`: connection reads may go on.
    pub may_read: bool,
    /// It holds `mcp:tools`: calls beyond reading may go on to the connection's policy.
    pub may_change: bool,
}

/// The connection ledger id under which external memory MCP tool calls are recorded.
pub const EXTERNAL_MEMORY_CONNECTION_ID: &str = "memory";

/// The tools outside clients get: each one binds to a connection, so every call passes the
/// gate.
pub const EXTERNAL_TOOLS: [&str; 5] = [
    "calendar",
    "reminders",
    "add_event",
    "add_reminder",
    "mcp_call",
];

/// Read-only external memory tools requiring `memory:read`.
pub const EXTERNAL_MEMORY_READ_TOOLS: [&str; 4] = [
    "memory_profile",
    "memory_recall",
    "memory_facts",
    "memory_graph",
];

/// Mutating external memory tools requiring `memory:write`.
pub const EXTERNAL_MEMORY_WRITE_TOOLS: [&str; 2] = ["memory_remember", "memory_forget"];

/// Every external memory tool exposed over `/mcp/external` when opted in and scoped.
pub const EXTERNAL_MEMORY_TOOLS: [&str; 6] = [
    "memory_profile",
    "memory_recall",
    "memory_facts",
    "memory_graph",
    "memory_remember",
    "memory_forget",
];

/// Read-only `jobq` extension tools exposed over `/mcp/external` when the `jobq` extension is
/// enabled and the caller holds `mcp:read` or `mcp:tools`.
pub const EXTERNAL_JOBQ_READ_TOOLS: [&str; 5] = [
    "jobq_status",
    "jobq_log",
    "jobq_wait",
    "jobq_machines",
    "jobq_lanes",
];

/// Mutating `jobq` extension tools exposed over `/mcp/external` when the `jobq` extension is
/// enabled and the caller holds `mcp:tools`.
pub const EXTERNAL_JOBQ_WRITE_TOOLS: [&str; 2] = ["jobq_submit", "jobq_cancel"];

/// Whether `name` is one of the 6 external memory MCP tools.
#[must_use]
pub fn is_external_memory_tool(name: &str) -> bool {
    EXTERNAL_MEMORY_TOOLS.contains(&name)
}

/// Whether `name` is one of the `jobq` extension MCP tools.
#[must_use]
pub fn is_external_jobq_tool(name: &str) -> bool {
    EXTERNAL_JOBQ_READ_TOOLS.contains(&name) || EXTERNAL_JOBQ_WRITE_TOOLS.contains(&name)
}

/// Whether external memory tool `name` mutates memory (requires `memory:write`).
#[must_use]
pub fn external_memory_tool_is_write(name: &str) -> bool {
    EXTERNAL_MEMORY_WRITE_TOOLS.contains(&name)
}

/// The gateway's own state: where it is, the issuer and its cached keys.
#[derive(Debug)]
pub(crate) struct InboundAuth {
    /// This server's address, without a final `/`.
    public_url: String,
    issuer: Option<InboundIssuer>,
    http: Option<reqwest::Client>,
    keys: tokio::sync::Mutex<KeyCache>,
}

#[derive(Debug, Default)]
struct KeyCache {
    set: Option<JwkSet>,
    fetched: Option<Instant>,
    attempted: Option<Instant>,
}

/// The claims an account token is read for.
#[derive(Debug, Deserialize)]
struct AccountClaims {
    sub: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Discovery {
    jwks_uri: String,
}

impl InboundAuth {
    pub(crate) fn new(public_url: &str, issuer: Option<InboundIssuer>) -> Self {
        let http = match &issuer {
            Some(InboundIssuer {
                keys: InboundKeys::Discover,
                ..
            }) => match super::http::shared_client() {
                Ok(client) => Some(client),
                Err(error) => {
                    tracing::error!(%error, "the inbound gateway can't reach the account's keys");
                    None
                }
            },
            _ => None,
        };
        let keys = match &issuer {
            Some(InboundIssuer {
                keys: InboundKeys::Fixed(set),
                ..
            }) => KeyCache {
                set: Some(set.clone()),
                fetched: Some(Instant::now()),
                attempted: Some(Instant::now()),
            },
            _ => KeyCache::default(),
        };
        Self {
            public_url: public_url.trim_end_matches('/').to_owned(),
            issuer,
            http,
            keys: tokio::sync::Mutex::new(keys),
        }
    }

    /// `/mcp/external` on this server: the resource every token must be for.
    pub(crate) fn resource(&self) -> String {
        format!("{}{MCP_EXTERNAL}", self.public_url)
    }

    /// Where its RFC 9728 metadata is.
    pub(crate) fn metadata_url(&self) -> String {
        format!("{}{PROTECTED_RESOURCE_MCP}", self.public_url)
    }

    /// The account token `token`'s caller, if every check passes.
    async fn account_caller(&self, token: &str) -> Result<InboundCaller, InboundRefusal> {
        let Some(issuer) = &self.issuer else {
            return Err(InboundRefusal::Invalid(
                "this server takes only client tokens made in Connections".to_owned(),
            ));
        };
        let header = jsonwebtoken::decode_header(token)
            .map_err(|_| InboundRefusal::Invalid("the token can't be read".to_owned()))?;
        if matches!(issuer.keys, InboundKeys::Discover)
            && matches!(
                header.alg,
                Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512
            )
        {
            return Err(InboundRefusal::Invalid(
                "the token algorithm is not asymmetric".to_owned(),
            ));
        }
        let key = self.key(issuer, header.kid.as_deref(), header.alg).await?;
        let mut validation = Validation::new(header.alg);
        let iss = issuer.issuer.trim_end_matches('/');
        validation.set_issuer(&[iss.to_owned(), format!("{iss}/")]);
        validation.set_audience(&[self.resource()]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        validation.validate_nbf = true;
        validation.leeway = 30;
        let data =
            jsonwebtoken::decode::<AccountClaims>(token, &key, &validation).map_err(|error| {
                use jsonwebtoken::errors::ErrorKind;
                InboundRefusal::Invalid(
                    match error.kind() {
                        ErrorKind::InvalidAudience => "the token is for another resource",
                        ErrorKind::ExpiredSignature => "the token expired",
                        ErrorKind::InvalidIssuer => "the token is from another issuer",
                        ErrorKind::MissingRequiredClaim(_) => "the token lacks a required claim",
                        _ => "the token could not be verified",
                    }
                    .to_owned(),
                )
            })?;
        let claims = data.claims;
        let granted: BTreeSet<&str> = claims
            .scope
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        let scopes: Vec<String> = SCOPES
            .iter()
            .filter(|s| granted.contains(*s))
            .map(|s| (*s).to_owned())
            .collect();
        if scopes.is_empty() {
            return Err(InboundRefusal::InsufficientScope);
        }
        let client = claims.azp.or(claims.client_id).unwrap_or(claims.sub);
        Ok(InboundCaller {
            client_id: format!("oauth:{}", client.chars().take(120).collect::<String>()),
            spaces: vec![SpaceId::PERSONAL],
            scopes,
        })
    }

    /// The issuer's key `kid` (none: its only key).
    async fn key(
        &self,
        issuer: &InboundIssuer,
        kid: Option<&str>,
        alg: Algorithm,
    ) -> Result<DecodingKey, InboundRefusal> {
        let mut cache = self.keys.lock().await;
        let discover = matches!(issuer.keys, InboundKeys::Discover);
        let stale = cache.fetched.is_none_or(|at| at.elapsed() >= KEYS_REFRESH);
        let unknown = cache
            .set
            .as_ref()
            .is_none_or(|set| find(set, kid).is_none());
        let may_fetch = cache.attempted.is_none_or(|at| at.elapsed() >= KEYS_RETRY);
        if discover && (stale || unknown) && may_fetch {
            cache.attempted = Some(Instant::now());
            match self.fetch_keys(issuer).await {
                Ok(set) => {
                    cache.set = Some(set);
                    cache.fetched = Some(Instant::now());
                }
                Err(why) => tracing::warn!(%why, "the account's signing keys couldn't be fetched"),
            }
        }
        let set = cache.set.as_ref().ok_or_else(|| {
            InboundRefusal::Invalid("the account's signing keys can't be had".to_owned())
        })?;
        let jwk = find(set, kid)
            .ok_or_else(|| InboundRefusal::Invalid("the token's key is unknown".to_owned()))?;
        if jwk.common.public_key_use == Some(PublicKeyUse::Encryption) {
            return Err(InboundRefusal::Invalid(
                "the token's key is for encryption".to_owned(),
            ));
        }
        if let Some(key_alg) = jwk.common.key_algorithm
            && Algorithm::try_from(key_alg).ok() != Some(alg)
        {
            return Err(InboundRefusal::Invalid(
                "the token algorithm does not match the key".to_owned(),
            ));
        }
        // A published symmetric key would let anyone holding it sign: never from discovery.
        if discover && matches!(jwk.algorithm, AlgorithmParameters::OctetKey(_)) {
            return Err(InboundRefusal::Invalid(
                "the key is not asymmetric".to_owned(),
            ));
        }
        DecodingKey::from_jwk(jwk)
            .map_err(|_| InboundRefusal::Invalid("the token's key can't be used".to_owned()))
    }

    async fn fetch_keys(&self, issuer: &InboundIssuer) -> Result<JwkSet, String> {
        let http = self.http.as_ref().ok_or("no HTTP client")?;
        let base = issuer.issuer.trim_end_matches('/');
        let discovery: Discovery = self
            .fetch_json(http, &format!("{base}/.well-known/openid-configuration"))
            .await?;
        self.fetch_json(http, &discovery.jwks_uri).await
    }

    async fn fetch_json<T: serde::de::DeserializeOwned>(
        &self,
        http: &reqwest::Client,
        url: &str,
    ) -> Result<T, String> {
        let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
        if !super::http::is_secure(&parsed) {
            return Err(format!("{url} is not https://"));
        }
        let response = http
            .get(parsed)
            .timeout(FETCH_TIMEOUT)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("{url} answered {}", response.status()));
        }
        let body = super::http::read_body(response, FETCH_LIMIT)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&body.bytes).map_err(|e| e.to_string())
    }
}

fn find<'a>(set: &'a JwkSet, kid: Option<&str>) -> Option<&'a jsonwebtoken::jwk::Jwk> {
    match kid {
        Some(kid) => set.find(kid),
        None if set.keys.len() == 1 => set.keys.first(),
        None => None,
    }
}

/// The SHA-256 of a grant's token, hex: all that is kept of it.
fn token_hash(token: &str) -> String {
    PayloadDigest::sha256_raw(token.as_bytes()).to_hex()
}

fn random_bytes(random: &dyn RandomSource, len: usize) -> Result<Vec<u8>, ConnectionError> {
    let mut bytes = vec![0u8; len];
    random
        .fill(&mut bytes)
        .map_err(|e| ConnectionError::Store(e.to_string()))?;
    Ok(bytes)
}

fn client_view(client: &InboundClient) -> InboundClientView {
    InboundClientView {
        id: client.id,
        name: client.name.clone(),
        client_id: client.client_id.clone(),
        spaces: client.spaces.clone(),
        scopes: client.scopes.clone(),
        created_at: timestamp_to_api(client.created_at),
        last_used_at: client.last_used_at.map(timestamp_to_api),
        revoked_at: client.revoked_at.map(timestamp_to_api),
        active: client.active(),
    }
}

impl ConnectionService {
    /// The home room of `space`, if it has one: where an outside client's calls run.
    pub async fn home_room(&self, space: SpaceId) -> Option<opensecond_core::RoomId> {
        match self.inner.storage.space_get(space).await {
            Ok(found) => found.and_then(|s| s.home),
            Err(error) => {
                tracing::warn!(%error, "a Space's home room couldn't be read");
                None
            }
        }
    }

    /// `/mcp/external` on this server.
    #[must_use]
    pub fn inbound_resource(&self) -> String {
        self.inner.inbound.resource()
    }

    /// Where the gateway's RFC 9728 metadata is, for the `401` header.
    #[must_use]
    pub fn inbound_metadata_url(&self) -> String {
        self.inner.inbound.metadata_url()
    }

    /// The gateway's RFC 9728 protected-resource metadata.
    #[must_use]
    pub fn protected_resource(&self) -> ProtectedResourceMetadata {
        ProtectedResourceMetadata {
            resource: self.inbound_resource(),
            authorization_servers: self
                .inner
                .inbound
                .issuer
                .iter()
                .map(|i| i.issuer.clone())
                .collect(),
            bearer_methods_supported: vec!["header".to_owned()],
            scopes_supported: SCOPES.iter().map(|s| (*s).to_owned()).collect(),
            resource_name: "OpenSecond connections".to_owned(),
        }
    }

    /// The caller for the presented credential, if accepted.
    ///
    /// # Errors
    ///
    /// [`InboundRefusal`].
    pub async fn inbound_caller(
        &self,
        token: Option<&str>,
    ) -> Result<InboundCaller, InboundRefusal> {
        let token = token.ok_or(InboundRefusal::Missing)?;
        if !token.starts_with(TOKEN_PREFIX) {
            return self.inner.inbound.account_caller(token).await;
        }
        let found = self
            .inner
            .storage
            .inbound_by_token_hash(&token_hash(token))
            .await
            .map_err(|error| {
                tracing::error!(%error, "an inbound client's grant couldn't be read");
                InboundRefusal::Invalid("the token couldn't be checked".to_owned())
            })?
            .ok_or_else(|| InboundRefusal::Invalid("unknown token".to_owned()))?;
        if !found.active() {
            return Err(InboundRefusal::Invalid(
                "the owner revoked this client's access".to_owned(),
            ));
        }
        if let Err(error) = self.inner.storage.inbound_touch(found.id, self.now()).await {
            tracing::warn!(%error, client = %found.client_id, "an inbound client's last use wasn't noted");
        }
        Ok(InboundCaller {
            client_id: found.client_id,
            spaces: found.spaces.into_iter().map(SpaceId::new).collect(),
            scopes: found.scopes,
        })
    }

    /// Every inbound client's grant.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn inbound_clients(&self) -> Result<InboundClientsPage, ConnectionError> {
        Ok(InboundClientsPage {
            clients: self
                .inner
                .storage
                .inbound_list()
                .await?
                .iter()
                .map(client_view)
                .collect(),
            resource: self.inbound_resource(),
        })
    }

    /// Makes a grant bound to `create`'s Spaces and scopes; its token, shown this once.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] for an unknown Space or scope; the database's.
    pub async fn create_inbound(
        &self,
        create: &InboundClientCreate,
    ) -> Result<InboundClientCreated, ConnectionError> {
        let unknown = self.unknown_spaces(&create.spaces).await?;
        if let Some(space) = unknown.first() {
            return Err(ConnectionError::Invalid(format!("No Space {space}.")));
        }
        let mut spaces = Vec::new();
        for space in &create.spaces {
            if !spaces.contains(space) {
                spaces.push(*space);
            }
        }
        let scopes = match &create.scopes {
            None => DEFAULT_SCOPES.iter().map(|s| (*s).to_owned()).collect(),
            Some(asked) => {
                if let Some(bad) = asked.iter().find(|s| !SCOPES.contains(&s.as_str())) {
                    return Err(ConnectionError::Invalid(format!(
                        "{bad} is not a scope: {SCOPE_READ}, {SCOPE_TOOLS}, {SCOPE_MEMORY_READ} \
                         or {SCOPE_MEMORY_WRITE}."
                    )));
                }
                SCOPES
                    .iter()
                    .filter(|s| asked.iter().any(|a| a == *s))
                    .map(|s| (*s).to_owned())
                    .collect()
            }
        };
        let random = self.inner.random.as_ref();
        let token = format!(
            "{TOKEN_PREFIX}{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes(random, 32)?)
        );
        let client_id = format!(
            "ic_{}",
            random_bytes(random, 10)?
                .iter()
                .flat_map(|b| [b >> 4, b & 0x0f])
                .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
                .collect::<String>()
        );
        let made = self
            .inner
            .storage
            .inbound_create(
                &NewInboundClient {
                    name: create.name.trim().to_owned(),
                    client_id,
                    spaces,
                    scopes,
                    token_hash: token_hash(&token),
                },
                self.now(),
            )
            .await?;
        Ok(InboundClientCreated {
            client: client_view(&made),
            token,
            resource: self.inbound_resource(),
        })
    }

    /// Revokes the grant `id` at once: its next call is refused.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::NotFound`]; the database's.
    pub async fn revoke_inbound(&self, id: i64) -> Result<(), ConnectionError> {
        if self.inner.storage.inbound_revoke(id, self.now()).await? {
            Ok(())
        } else {
            Err(ConnectionError::NotFound)
        }
    }

    /// Reads the persisted external memory sharing settings (strictly OFF and empty by default).
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn external_memory_settings(
        &self,
    ) -> Result<ExternalMemorySettings, ConnectionError> {
        Ok(self.inner.storage.external_memory_settings().await?)
    }

    /// Reads the external memory sharing config for the REST API, omitting deleted Spaces.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn inbound_memory_config(&self) -> Result<InboundMemoryConfig, ConnectionError> {
        let settings = self.external_memory_settings().await?;
        let existing: BTreeSet<i64> = self
            .inner
            .storage
            .spaces_list()
            .await?
            .into_iter()
            .map(|s| s.id.get())
            .collect();
        let allowed_spaces = settings
            .allowed_spaces
            .into_iter()
            .map(SpaceId::get)
            .filter(|id| existing.contains(id))
            .collect();
        Ok(InboundMemoryConfig {
            external_memory_enabled: settings.external_memory_enabled,
            allowed_spaces,
        })
    }

    /// Validates and persists the external memory sharing config.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] if any Space id is unknown or non-positive; the database's.
    pub async fn update_inbound_memory_config(
        &self,
        config: &InboundMemoryConfig,
    ) -> Result<InboundMemoryConfig, ConnectionError> {
        let unknown = self.unknown_spaces(&config.allowed_spaces).await?;
        if let Some(space) = unknown.first() {
            return Err(ConnectionError::Invalid(format!("No Space {space}.")));
        }
        let settings = ExternalMemorySettings {
            external_memory_enabled: config.external_memory_enabled,
            allowed_spaces: config
                .allowed_spaces
                .iter()
                .copied()
                .map(SpaceId::new)
                .collect(),
        }
        .normalized();
        self.inner
            .storage
            .set_external_memory_settings(&settings)
            .await?;
        Ok(InboundMemoryConfig {
            external_memory_enabled: settings.external_memory_enabled,
            allowed_spaces: settings
                .allowed_spaces
                .into_iter()
                .map(SpaceId::get)
                .collect(),
        })
    }

    /// Enforces Gates 1–3 for an external memory MCP tool call and appends a ledger row naming
    /// `caller.client_id` for every decision (allowed or refused).
    #[expect(
        clippy::too_many_lines,
        reason = "enforces Gates 1-3 in order and records the ledger entry"
    )]
    pub async fn admit_external_memory(
        &self,
        caller: &InboundCaller,
        tool: &str,
        args: &Value,
    ) -> Admission {
        let space = caller.space_of(args);
        let is_write = external_memory_tool_is_write(tool);
        let action_group = if is_write { "write" } else { "read" };
        let required_scope = if is_write {
            SCOPE_MEMORY_WRITE
        } else {
            SCOPE_MEMORY_READ
        };
        let payload_bytes = serde_json::to_vec(args).unwrap_or_default();
        let entry = LedgerEntry {
            at: self.now(),
            connection_id: EXTERNAL_MEMORY_CONNECTION_ID.to_owned(),
            kind: "mcp".to_owned(),
            action_group: action_group.to_owned(),
            tool: tool.to_owned(),
            space_id: space.get().to_string(),
            scope_id: None,
            task_id: None,
            agent_id: format!("inbound:{}", caller.client_id),
            inbound_client: Some(caller.client_id.clone()),
            standing_ok: false,
            as_owner: false,
            payload_digest: Some(
                PayloadDigest::sha256_raw(&payload_bytes)
                    .as_bytes()
                    .to_vec(),
            ),
            ..LedgerEntry::default()
        };

        // Gate 1: master external memory switch (instant kill-switch when OFF).
        let settings = match self.external_memory_settings().await {
            Ok(settings) => settings,
            Err(error) => {
                return self
                    .refuse(
                        entry,
                        "paused",
                        format!(
                            "external_memory_disabled: external memory settings couldn't be \
                             checked ({error}); nothing was done."
                        ),
                    )
                    .await;
            }
        };
        if !settings.external_memory_enabled {
            return self
                .refuse(
                    entry,
                    "paused",
                    "external_memory_disabled: external memory sharing is off. The owner can \
                     turn it on in Connections."
                        .to_owned(),
                )
                .await;
        }

        // Gate 2a: caller token's allowed Spaces.
        if !caller.spaces.contains(&space) {
            return self
                .refuse(
                    entry,
                    "space_denied",
                    format!(
                        "inbound_space_denied: this client may act only in the Spaces the owner \
                         granted it, and Space {} isn't one.",
                        space.get()
                    ),
                )
                .await;
        }

        // Gate 2b: server-wide per-Space opt-in allow-list.
        if !settings.allowed_spaces.contains(&space) {
            return self
                .refuse(
                    entry,
                    "space_denied",
                    format!(
                        "external_memory_space_denied: Space {} is not opted in for external \
                         memory sharing. The owner can enable it in Connections.",
                        space.get()
                    ),
                )
                .await;
        }

        // Gate 3: caller token's memory scope.
        if !caller.has_scope(required_scope) {
            return self
                .refuse(
                    entry,
                    "never",
                    format!(
                        "inbound_scope: {tool} requires the {required_scope} scope, which only \
                         the owner can grant."
                    ),
                )
                .await;
        }

        Admission::Run(Pass {
            entry: Some(Box::new(LedgerEntry {
                decision: "allowed".to_owned(),
                ..entry
            })),
            observed: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller(scopes: &[&str]) -> InboundCaller {
        InboundCaller {
            client_id: "ic_1".to_owned(),
            spaces: vec![SpaceId::new(2), SpaceId::new(3)],
            scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn a_call_acts_in_the_space_it_names_or_the_caller_s_first() {
        let caller = caller(&[SCOPE_READ]);
        assert_eq!(caller.space_of(&serde_json::json!({})), SpaceId::new(2));
        assert_eq!(
            caller.space_of(&serde_json::json!({ "space": 3 })),
            SpaceId::new(3)
        );
        assert_eq!(
            caller.space_of(&serde_json::json!({ "space": 9 })),
            SpaceId::new(9),
            "named as asked: the gate refuses it"
        );
    }

    #[test]
    fn a_token_is_kept_only_as_its_hash() {
        let hash = token_hash("osmcp_abc");
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, token_hash("osmcp_abd"));
        assert!(!hash.contains("abc"));
    }

    #[test]
    fn the_resource_and_its_metadata_are_on_this_server() {
        let auth = InboundAuth::new("https://home.example.com/", None);
        assert_eq!(auth.resource(), "https://home.example.com/mcp/external");
        assert_eq!(
            auth.metadata_url(),
            "https://home.example.com/.well-known/oauth-protected-resource/mcp/external"
        );
    }
}
