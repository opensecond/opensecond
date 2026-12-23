//! The MCP client host (ADR 0046 Sections 1 and 4): MCP servers the owner adds, remote
//! (Streamable HTTP with SSE answers) or local (`stdio`), run by `opensecond-connector-mcp`.
//!
//! - **Probe** (`POST /api/connections/mcp/probe`): `initialize` and `tools/list`, each tool's
//!   group from `classify_tool`, and how the server signs in. Nothing is saved.
//! - **Add** (`POST /api/connections/mcp`): a server that needs no sign-in, or takes an API key,
//!   is connected at once; one that signs in with OAuth gets MCP authorization (RFC 9728
//!   protected-resource metadata, RFC 8414 server metadata, RFC 7591 registration, PKCE `S256`
//!   and an RFC 8707 resource) through the auth broker; a local command is an install, so it is
//!   never run without the owner's explicit OK.
//! - **Tools**: the agents reach an added server's tools through `mcp_tools` and `mcp_call`, and
//!   every call goes through the connection gate. A changed tool list (its hash) reclassifies
//!   the groups before the gate decides.
//!
//! A remote address must be `https` and must not resolve to a private, loopback or link-local
//! address. A [`ProcessLauncher`] decides how a local command runs.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use opensecond_api::connections::{
    GroupPolicy, McpAuthMode, McpGroupView, McpProbe, McpProbeRequest, McpServerInfoView,
    McpToolView,
};
use opensecond_connector_core::{ConnectorError, RetryDirective, SecretStore, TenantKey};
use opensecond_connector_mcp::{
    McpConnector, McpConnectorConfig, McpServerConfig, McpToolDefinition, McpToolKind,
    McpTransport, classify_tool,
};
use opensecond_connector_oauth::{
    ClientRegistrationRequest, OAuthDiscoveryClient, UrlPolicy, is_public_ip,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::auth::{CLIENT_ID, CLIENT_SECRET, ConnectorConfig, OAuthEndpoints};

/// The vault key of an MCP server's API key.
pub const API_KEY: &str = "api-key";
/// The vault key prefix of a local server's environment values.
const ENV_PREFIX: &str = "env:";
/// The client name the host gives servers.
const CLIENT_NAME: &str = "OpenSecond";

/// How a local (`stdio`) MCP server's command is run.
pub trait ProcessLauncher: fmt::Debug + Send + Sync {
    /// The transport that runs `command` with `args` and `env`, or why it can't run here.
    ///
    /// # Errors
    ///
    /// Why this command isn't run here.
    fn transport(
        &self,
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
    ) -> Result<McpTransport, String>;
}

/// Runs a local server as a child process of the server, with only the environment it is given
/// (and the few variables every process needs), killed when the server lets it go.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalLauncher;

impl ProcessLauncher for LocalLauncher {
    fn transport(
        &self,
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
    ) -> Result<McpTransport, String> {
        let command = command.trim();
        if command.is_empty() {
            return Err("there is no command".to_owned());
        }
        if command.contains(['\0', '\n']) || args.iter().any(|a| a.contains('\0')) {
            return Err("the command or an argument holds a character a command can't".to_owned());
        }
        let path = std::path::Path::new(command);
        if path.components().count() > 1 && !path.is_absolute() {
            return Err(
                "a command is a program name on the PATH or an absolute path, never a relative one"
                    .to_owned(),
            );
        }
        Ok(McpTransport::Stdio {
            command: command.to_owned(),
            args: args.to_vec(),
            env: env.clone(),
            cwd: None,
        })
    }
}

/// Runs no local server: this server takes remote ones only.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLauncher;

impl ProcessLauncher for NoLauncher {
    fn transport(
        &self,
        _: &str,
        _: &[String],
        _: &BTreeMap<String, String>,
    ) -> Result<McpTransport, String> {
        Err("this server doesn't run local MCP servers".to_owned())
    }
}

/// Why a probe or an add was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum McpError {
    /// The request isn't one server: a `url` or a `command`, not both and not neither.
    #[error("{0}")]
    Invalid(String),
    /// A remote address the host never reaches (`http`, a private or link-local address).
    #[error("{0}")]
    Unsafe(String),
    /// A local command needs the owner's OK first.
    #[error("{0}")]
    NeedsOk(String),
    /// The server couldn't be reached or answered wrong.
    #[error("{0}")]
    Unreachable(String),
}

/// One tool and its group, as kept with the connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptTool {
    /// Its name.
    pub name: String,
    /// `read`, `change` or `delete`.
    pub group: String,
    /// What it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its input schema.
    #[serde(default)]
    pub input_schema: Value,
}

/// A server's tools, classified, and their list's hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classified {
    /// The tool list's hash, from the library.
    pub hash: String,
    /// The tools.
    pub tools: Vec<KeptTool>,
}

/// A remote server, as a probe found it.
#[derive(Clone, Debug)]
pub enum Found {
    /// It answered: its name and tools.
    Open {
        /// `initialize`'s `serverInfo`.
        info: McpServerInfoView,
        /// Its tools.
        tools: Classified,
    },
    /// It signs in with OAuth (MCP authorization).
    OAuth(Box<opensecond_connector_oauth::McpAuthorizationDiscovery>),
    /// It takes a key.
    ApiKey,
}

/// The MCP host. Cheap to clone.
#[derive(Clone, Debug)]
pub struct McpHost {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    connector: McpConnector,
    launcher: Arc<dyn ProcessLauncher>,
    policy: UrlPolicy,
    ttl: u64,
    bound: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl McpHost {
    /// The host: local servers through `launcher`; remote ones under `policy` (strict:
    /// `https` and public addresses only); a server's tool list re-read (and reclassified when
    /// it changed) once it is `ttl` seconds old.
    ///
    /// # Panics
    ///
    /// Never: an empty configuration is always valid.
    #[must_use]
    pub fn new(launcher: Arc<dyn ProcessLauncher>, policy: UrlPolicy, ttl: u64) -> Self {
        #[expect(
            clippy::expect_used,
            reason = "an empty configuration always validates"
        )]
        let connector =
            McpConnector::new(McpConnectorConfig::new()).expect("an empty MCP configuration");
        Self {
            inner: Arc::new(Inner {
                connector,
                launcher,
                policy,
                ttl,
                bound: std::sync::Mutex::default(),
            }),
        }
    }

    /// The remote-address policy.
    #[must_use]
    pub fn policy(&self) -> UrlPolicy {
        self.inner.policy
    }

    /// Checks a remote server's address: `https`, no credentials or fragment, and every address
    /// it resolves to public (loopback only where the policy allows it).
    ///
    /// # Errors
    ///
    /// [`McpError::Unsafe`].
    pub async fn guard_url(&self, raw: &str) -> Result<url::Url, McpError> {
        let url = self
            .inner
            .policy
            .check(raw)
            .map_err(|e| McpError::Unsafe(unsafe_words(&e.to_string())))?;
        let host = url
            .host_str()
            .ok_or_else(|| McpError::Unsafe("The address has no host.".to_owned()))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let port = url.port_or_known_default().unwrap_or(443);
        let addresses: Vec<IpAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|e| McpError::Unreachable(format!("{host} doesn't resolve: {e}")))?
                .map(|a| a.ip())
                .collect(),
        };
        if addresses.is_empty() {
            return Err(McpError::Unreachable(format!("{host} doesn't resolve.")));
        }
        for ip in addresses {
            let allowed =
                is_public_ip(ip) || (self.inner.policy.allow_loopback && ip.is_loopback());
            if !allowed {
                return Err(McpError::Unsafe(format!(
                    "{host} resolves to a private, loopback or link-local address ({ip}); MCP \
                     servers are reached on public addresses only."
                )));
            }
        }
        Ok(url)
    }

    /// The server configuration of a remote `url`.
    fn remote(&self, url: &str, auth: Option<&str>) -> McpServerConfig {
        let config = McpServerConfig::new(url)
            .with_client_info(CLIENT_NAME, env!("CARGO_PKG_VERSION"))
            .with_tool_list_ttl_secs(self.inner.ttl)
            .with_require_auth(auth.is_some());
        match auth {
            Some(key) => config.with_token_secret_key(key),
            None => config,
        }
    }

    /// The server configuration of a local command.
    fn local(
        &self,
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
    ) -> Result<McpServerConfig, McpError> {
        let transport = self
            .inner
            .launcher
            .transport(command, args, env)
            .map_err(|why| McpError::Invalid(format!("That command isn't run here: {why}.")))?;
        Ok(McpServerConfig::stdio(transport)
            .with_client_info(CLIENT_NAME, env!("CARGO_PKG_VERSION"))
            .with_tool_list_ttl_secs(self.inner.ttl))
    }

    /// Looks at a server and keeps nothing.
    ///
    /// # Errors
    ///
    /// [`McpError`].
    pub async fn probe(
        &self,
        request: &McpProbeRequest,
        secrets: &dyn SecretStore,
    ) -> Result<McpProbe, McpError> {
        match one_server(request)? {
            Target::Remote(url) => {
                let url = self.guard_url(url).await?;
                let found = self.find(url.as_str(), None, secrets).await?;
                Ok(match found {
                    Found::Open { info, tools } => {
                        probe_view("http", Some(info), McpAuthMode::None, &tools, false)
                    }
                    Found::OAuth(_) => {
                        probe_view("http", None, McpAuthMode::Oauth, &empty(), false)
                    }
                    Found::ApiKey => probe_view("http", None, McpAuthMode::ApiKey, &empty(), false),
                })
            }
            Target::Local(command) => {
                let config = self.local(command, &request.args, &request.env)?;
                let (info, tools) = self.open_once(config, secrets).await?;
                Ok(probe_view(
                    "stdio",
                    Some(info),
                    McpAuthMode::None,
                    &tools,
                    true,
                ))
            }
        }
    }

    /// What a remote server at `url` is: open (its tools), OAuth, or a key. `key` is the vault
    /// key its API key is under, when the owner gave one.
    ///
    /// # Errors
    ///
    /// [`McpError::Unreachable`].
    pub async fn find(
        &self,
        url: &str,
        key: Option<&str>,
        secrets: &dyn SecretStore,
    ) -> Result<Found, McpError> {
        match self.open_once(self.remote(url, key), secrets).await {
            Ok((info, tools)) => Ok(Found::Open { info, tools }),
            Err(McpError::Unreachable(why)) if why.starts_with(AUTH_MARK) && key.is_none() => {
                let discovery = OAuthDiscoveryClient::with_policy(self.inner.policy)
                    .map_err(|e| McpError::Unreachable(e.to_string()))?;
                match discovery.discover_mcp_authorization(url, None).await {
                    Ok(found) => Ok(Found::OAuth(Box::new(found))),
                    Err(_) => Ok(Found::ApiKey),
                }
            }
            Err(McpError::Unreachable(why)) if why.starts_with(AUTH_MARK) => Err(
                McpError::Unreachable("The server refused that key.".to_owned()),
            ),
            Err(other) => Err(other),
        }
    }

    /// Opens a throwaway session with `config`: its `serverInfo` and its tools.
    async fn open_once(
        &self,
        config: McpServerConfig,
        secrets: &dyn SecretStore,
    ) -> Result<(McpServerInfoView, Classified), McpError> {
        let connector = McpConnector::new(McpConnectorConfig::new())
            .map_err(|e| McpError::Invalid(e.to_string()))?;
        let tenant = TenantKey::owner("mcp-probe");
        connector
            .bind_tenant_server(&tenant, config)
            .map_err(|e| McpError::Invalid(e.to_string()))?;
        let answer = async {
            let info = connector
                .discover_server(&tenant, secrets)
                .await
                .map_err(|e| reach(&e))?;
            let list = connector
                .list_tools(&tenant, secrets)
                .await
                .map_err(|e| reach(&e))?;
            Ok((info_view(&info), classify(&list.version, &list.tools)))
        }
        .await;
        connector.close_session(&tenant).await;
        answer
    }

    /// Registers a client with the authorization server (RFC 7591) for coming back to
    /// `redirect`; what the connection keeps of the server and the client's credentials.
    ///
    /// # Errors
    ///
    /// [`McpError::Unreachable`] when the server takes no registration or refuses it.
    pub async fn register(
        &self,
        found: &opensecond_connector_oauth::McpAuthorizationDiscovery,
        redirect: &str,
    ) -> Result<(OAuthEndpoints, String, Option<String>), McpError> {
        let server = &found.authorization_server;
        let endpoint = server.registration_endpoint.as_deref().ok_or_else(|| {
            McpError::Unreachable(
                "The server signs in with OAuth but takes no client registration.".to_owned(),
            )
        })?;
        let discovery = OAuthDiscoveryClient::with_policy(self.inner.policy)
            .map_err(|e| McpError::Unreachable(e.to_string()))?;
        let mut request = ClientRegistrationRequest::public_pkce_client(CLIENT_NAME, [redirect])
            .with_software("opensecond", env!("CARGO_PKG_VERSION"));
        let scopes = found.resource.scopes_supported.clone();
        if !scopes.is_empty() {
            request = request.with_scope(scopes.join(" "));
        }
        let registered = discovery
            .register_client(endpoint, &request, None)
            .await
            .map_err(|e| McpError::Unreachable(e.to_string()))?;
        let endpoints = OAuthEndpoints {
            authorize: server.authorization_endpoint.clone().unwrap_or_default(),
            token: server.token_endpoint.clone().unwrap_or_default(),
            revoke: server.revocation_endpoint.clone(),
            resource: Some(found.resource.resource.clone()),
            scopes,
        };
        Ok((
            endpoints,
            registered.client_id.clone(),
            registered.client_secret.clone(),
        ))
    }

    /// Binds the connection `id` as `config` says, so its calls reach it.
    ///
    /// # Errors
    ///
    /// [`McpError`].
    pub async fn bind(
        &self,
        id: &str,
        config: &ConnectorConfig,
        vault: &super::vault::ConnectionVault,
    ) -> Result<(), McpError> {
        let server = if let Some(url) = &config.url {
            let key = match config.auth_mode.as_deref() {
                Some("api_key") => Some(API_KEY),
                Some("oauth") => Some(opensecond_connector_oauth::DEFAULT_OAUTH_ACCESS_TOKEN_KEY),
                _ => None,
            };
            self.remote(url, key)
        } else if let Some(command) = &config.command {
            let mut env = BTreeMap::new();
            for key in &config.env_keys {
                let value = vault
                    .get(id, &format!("{ENV_PREFIX}{key}"))
                    .await
                    .map_err(|e| McpError::Invalid(e.to_string()))?
                    .unwrap_or_default();
                env.insert(key.clone(), value);
            }
            self.local(command, &config.args, &env)?
        } else {
            return Err(McpError::Invalid(format!(
                "{id} has no address or command."
            )));
        };
        self.inner
            .connector
            .bind_tenant_server(&TenantKey::owner(id), server)
            .map_err(|e| McpError::Invalid(e.to_string()))?;
        self.bound().insert(id.to_owned());
        Ok(())
    }

    fn bound(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeSet<String>> {
        self.inner
            .bound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The tools of the bound connection `id`, as its server lists them now (the library
    /// caches the list for a few minutes).
    ///
    /// # Errors
    ///
    /// [`McpError::Unreachable`].
    pub async fn tools(&self, id: &str, secrets: &dyn SecretStore) -> Result<Classified, McpError> {
        let list = self
            .inner
            .connector
            .list_tools(&TenantKey::owner(id), secrets)
            .await
            .map_err(|e| reach(&e))?;
        Ok(classify(&list.version, &list.tools))
    }

    /// Calls `tool` on the bound connection `id`.
    ///
    /// # Errors
    ///
    /// The server's or the transport's words.
    pub async fn call(
        &self,
        id: &str,
        tool: &str,
        arguments: Value,
        secrets: &dyn SecretStore,
    ) -> Result<Value, ConnectorError> {
        self.inner
            .connector
            .call_tool(&TenantKey::owner(id), tool, arguments, secrets)
            .await
    }

    /// Lets the connection `id` go (and stops its local process).
    pub async fn close(&self, id: &str) {
        self.bound().remove(id);
        self.inner
            .connector
            .close_session(&TenantKey::owner(id))
            .await;
    }

    /// Whether the connection `id` is bound.
    #[must_use]
    pub fn is_bound(&self, id: &str) -> bool {
        self.bound().contains(id)
    }
}

/// What an `AuthExpired` from the library reads as here.
const AUTH_MARK: &str = "auth:";

fn reach(error: &ConnectorError) -> McpError {
    if matches!(error.directive, RetryDirective::AuthExpired) {
        McpError::Unreachable(format!("{AUTH_MARK} {}", error.message))
    } else {
        McpError::Unreachable(format!("The MCP server didn't answer: {}", error.message))
    }
}

fn unsafe_words(why: &str) -> String {
    format!(
        "That address isn't one MCP servers are reached at ({why}): https, and a public host only."
    )
}

enum Target<'a> {
    Remote(&'a str),
    Local(&'a str),
}

fn one_server(request: &McpProbeRequest) -> Result<Target<'_>, McpError> {
    let url = request
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    let command = request
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    match (url, command) {
        (Some(url), None) if request.args.is_empty() && request.env.is_empty() => {
            Ok(Target::Remote(url))
        }
        (None, Some(command)) => Ok(Target::Local(command)),
        _ => Err(McpError::Invalid(
            "One server: a url, or a command (with args and env).".to_owned(),
        )),
    }
}

/// Which server a request names, for the add path.
pub(crate) fn target(request: &McpProbeRequest) -> Result<(Option<&str>, Option<&str>), McpError> {
    Ok(match one_server(request)? {
        Target::Remote(url) => (Some(url), None),
        Target::Local(command) => (None, Some(command)),
    })
}

/// Each tool's group, deterministic from its annotations and name.
#[must_use]
pub fn classify(hash: &str, tools: &[McpToolDefinition]) -> Classified {
    let mut kept: Vec<KeptTool> = tools
        .iter()
        .map(|tool| KeptTool {
            name: tool.name.clone(),
            group: kind_group(classify_tool(tool)).to_owned(),
            description: tool.description.clone(),
            input_schema: tool.input_schema.clone(),
        })
        .collect();
    kept.sort_by(|a, b| a.name.cmp(&b.name));
    Classified {
        hash: hash.to_owned(),
        tools: kept,
    }
}

const fn kind_group(kind: McpToolKind) -> &'static str {
    match kind {
        McpToolKind::Read => "read",
        McpToolKind::Change => "change",
        McpToolKind::Delete => "delete",
    }
}

fn empty() -> Classified {
    Classified {
        hash: String::new(),
        tools: Vec::new(),
    }
}

fn info_view(info: &opensecond_connector_mcp::McpServerInfo) -> McpServerInfoView {
    McpServerInfoView {
        name: info.name.clone(),
        version: Some(info.version.clone()).filter(|v| !v.is_empty()),
        title: info.title.clone(),
    }
}

/// The probe's answer.
#[must_use]
pub fn probe_view(
    transport: &str,
    info: Option<McpServerInfoView>,
    auth: McpAuthMode,
    tools: &Classified,
    install: bool,
) -> McpProbe {
    McpProbe {
        transport: transport.to_owned(),
        server_info: info,
        auth,
        tools: tools
            .tools
            .iter()
            .map(|t| McpToolView {
                name: t.name.clone(),
                group: t.group.clone(),
                description: t.description.clone(),
            })
            .collect(),
        groups: groups(tools),
        install,
    }
}

/// The groups of `tools`, in order, each with how many tools it has.
#[must_use]
pub fn groups(tools: &Classified) -> Vec<McpGroupView> {
    ["read", "change", "delete"]
        .into_iter()
        .filter_map(|id| {
            let count = tools.tools.iter().filter(|t| t.group == id).count();
            (count > 0).then(|| McpGroupView {
                id: id.to_owned(),
                tools: u32::try_from(count).unwrap_or(u32::MAX),
                default_policy: if id == "read" {
                    GroupPolicy::Allow
                } else {
                    GroupPolicy::Ask
                },
            })
        })
        .collect()
}

/// The vault key of a local server's environment value `key`.
#[must_use]
pub fn env_key(key: &str) -> String {
    format!("{ENV_PREFIX}{key}")
}

/// The vault keys of a registered OAuth client.
#[must_use]
pub const fn client_keys() -> (&'static str, &'static str) {
    (CLIENT_ID, CLIENT_SECRET)
}

#[cfg(test)]
mod tests {
    use opensecond_connector_mcp::McpToolAnnotations;

    use super::*;

    fn tool(name: &str, read_only: Option<bool>, destructive: Option<bool>) -> McpToolDefinition {
        McpToolDefinition::new(name).with_annotations(McpToolAnnotations {
            read_only_hint: read_only,
            destructive_hint: destructive,
            ..McpToolAnnotations::default()
        })
    }

    #[test]
    fn tools_are_grouped_by_what_they_do() {
        let classified = classify(
            "h1",
            &[
                tool("list_issues", Some(true), None),
                tool("create_issue", None, None),
                tool("delete_issue", None, Some(true)),
                McpToolDefinition::new("frobnicate"),
            ],
        );
        let group = |name: &str| {
            classified
                .tools
                .iter()
                .find(|t| t.name == name)
                .map(|t| t.group.clone())
        };
        assert_eq!(group("list_issues").as_deref(), Some("read"));
        assert_eq!(group("create_issue").as_deref(), Some("change"));
        assert_eq!(group("delete_issue").as_deref(), Some("delete"));
        // No signal at all: the cautious default.
        assert_eq!(group("frobnicate").as_deref(), Some("change"));
        let views = groups(&classified);
        assert_eq!(views[0].id, "read");
        assert_eq!(views[0].default_policy, GroupPolicy::Allow);
        assert!(
            views[1..]
                .iter()
                .all(|g| g.default_policy == GroupPolicy::Ask)
        );
    }

    #[test]
    fn one_server_is_a_url_or_a_command() {
        let url = McpProbeRequest {
            url: Some("https://mcp.example.com".to_owned()),
            ..McpProbeRequest::default()
        };
        assert!(matches!(one_server(&url), Ok(Target::Remote(_))));
        let both = McpProbeRequest {
            command: Some("notes".to_owned()),
            ..url
        };
        assert!(one_server(&both).is_err());
        assert!(one_server(&McpProbeRequest::default()).is_err());
    }

    #[tokio::test]
    async fn private_loopback_and_plain_http_addresses_are_refused() {
        let host = McpHost::new(Arc::new(NoLauncher), UrlPolicy::strict(), 60);
        for bad in [
            "http://mcp.example.com/mcp",
            "https://127.0.0.1/mcp",
            "https://10.0.0.5/mcp",
            "https://169.254.169.254/latest",
            "https://[::1]/mcp",
            "https://192.168.1.10/mcp",
            "https://localhost/mcp",
            "https://user:pw@mcp.example.com/mcp",
        ] {
            assert!(
                matches!(host.guard_url(bad).await, Err(McpError::Unsafe(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_relative_command_is_refused_and_a_bare_one_runs() {
        let env = BTreeMap::new();
        assert!(LocalLauncher.transport("./server", &[], &env).is_err());
        assert!(LocalLauncher.transport("bin/server", &[], &env).is_err());
        assert!(
            LocalLauncher
                .transport("npx", &["-y".to_owned()], &env)
                .is_ok()
        );
        assert!(LocalLauncher.transport("/usr/bin/env", &[], &env).is_ok());
        assert!(NoLauncher.transport("npx", &[], &env).is_err());
    }
}
