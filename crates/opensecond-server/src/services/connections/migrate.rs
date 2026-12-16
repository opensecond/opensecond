//! The one-time move of the messaging area's own sign-ins onto the connector library (ADR 0046
//! Section 5), run once per start before the first use:
//!
//! - Each Gmail account's `gmail-<account>-refresh` secret becomes an OAuth record sealed in the
//!   vault under `gmail:<account>` (its access token expired, so the first use refreshes it),
//!   its history id moves into the connector cursor table, and the plaintext secret file is
//!   deleted.
//! - Each Slack workspace's user token (`slack-<workspace>-user`) is sealed in the vault under
//!   `slack:<workspace>`, where `slack_send` posts with it through the connector library. The
//!   messaging area still reads the workspace with the file until its reading moves too.
//!
//! A connection the store has already is left as it is, so running it again changes nothing.

use jiff::Timestamp;
use opensecond_connector_core::{BoxFuture, TenantKey};
use opensecond_connector_gmail::GmailCursor;
use opensecond_connector_oauth::{
    DEFAULT_OAUTH_ACCESS_TOKEN_KEY, OAuthTokenStore, SecretCipher, StoredOAuthRecord,
};
use opensecond_core::messaging::mail::{account_of_secret, refresh_secret};
use opensecond_core::messaging::slack::{user_token_secret, workspace_of_secret};
use opensecond_db::{SettingKey, StoredConnector};
use std::collections::BTreeMap;

use super::ConnectionService;
use super::apps::GMAIL;
use super::auth::ConnectorConfig;
use crate::services::messaging::gmail::{MailAccount, MailAuth};
use crate::services::messaging::secrets::Secrets;

/// The Gmail accounts' state as the messaging area keeps it.
const GMAIL_ACCOUNTS: SettingKey<BTreeMap<String, MailAccount>> = SettingKey::new("gmail");

impl ConnectionService {
    /// Moves the messaging area's own sign-ins into the vault, once per start.
    pub async fn migrate_legacy(&self) {
        self.inner
            .migrated
            .get_or_init(|| async {
                if let Err(error) = self.migrate(&self.inner.settings).await {
                    tracing::warn!(%error, "moving the messaging sign-ins into the vault");
                }
            })
            .await;
    }

    async fn migrate(&self, settings: &opensecond_db::SettingStore) -> Result<(), String> {
        let secrets = Secrets::new(self.inner.secrets_dir.clone());
        let now = self.now();
        let states = settings
            .get_or(&GMAIL_ACCOUNTS, BTreeMap::new())
            .await
            .unwrap_or_default();
        for name in secrets.names().await {
            if let Some(account) = account_of_secret(&name) {
                self.move_gmail(&secrets, account, states.get(account), now)
                    .await?;
            } else if let Some(workspace) = workspace_of_secret(&name) {
                self.move_slack(&secrets, workspace, now).await?;
            }
        }
        Ok(())
    }

    async fn move_gmail(
        &self,
        secrets: &Secrets,
        account: &str,
        state: Option<&MailAccount>,
        now: Timestamp,
    ) -> Result<(), String> {
        let id = format!("gmail:{account}");
        let refresh = secrets.read(&refresh_secret(account)).await;
        if refresh.is_empty() {
            return Ok(());
        }
        if self
            .inner
            .connectors
            .get(&id)
            .await
            .map_err(|e| e.to_string())?
            .is_none()
        {
            let config = ConnectorConfig {
                scopes: GMAIL.scopes(false),
                ..ConnectorConfig::default()
            };
            let stored = StoredConnector {
                id: id.clone(),
                connector: "gmail".to_owned(),
                account: state.and_then(|s| s.email.clone()),
                label: Some(account.to_owned()),
                config: config.to_json(),
                auth: "connected".to_owned(),
                created_at: Some(now),
                ..StoredConnector::default()
            };
            let vault = self.inner.broker.vault();
            let tenant = TenantKey::owner(id.clone());
            let aad = tenant.to_string();
            let sealed_access = SecretCipher::seal(vault, &aad, b"")
                .await
                .map_err(|e| e.to_string())?;
            let sealed_refresh = SecretCipher::seal(vault, &aad, refresh.as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            let stamp = opensecond_connector_core::Timestamp::from_unix_secs(now.as_second());
            let record = StoredOAuthRecord {
                tenant,
                provider_id: id.clone(),
                access_token: sealed_access,
                refresh_token: Some(sealed_refresh),
                scopes: config.scopes.clone(),
                // Expired: the first use refreshes it.
                expires_at_utc: opensecond_connector_core::Timestamp::from_unix_secs(0),
                reauth_required: false,
                updated_at_utc: stamp,
            };
            vault.put_record(&record).await.map_err(|e| e.to_string())?;
            self.inner
                .connectors
                .put(&stored, now)
                .await
                .map_err(|e| e.to_string())?;
            if let Some(history) = state.and_then(|s| s.history.clone()) {
                self.put_gmail_cursor(account, Some(&history)).await;
            }
        }
        secrets
            .remove(&refresh_secret(account))
            .await
            .map_err(|e| e.to_string())?;
        tracing::info!(connection = %id, "moved a Gmail sign-in into the vault");
        Ok(())
    }

    async fn move_slack(
        &self,
        secrets: &Secrets,
        workspace: &str,
        now: Timestamp,
    ) -> Result<(), String> {
        let token = secrets.read(&user_token_secret(workspace)).await;
        if token.is_empty() {
            return Ok(());
        }
        let id = format!("slack:{workspace}");
        if self
            .inner
            .connectors
            .get(&id)
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Ok(());
        }
        self.inner
            .broker
            .vault()
            .put(&id, DEFAULT_OAUTH_ACCESS_TOKEN_KEY, &token)
            .await
            .map_err(|e| e.to_string())?;
        let stored = StoredConnector {
            id,
            connector: "slack".to_owned(),
            account: Some(workspace.to_owned()),
            label: Some(workspace.to_owned()),
            auth: "connected".to_owned(),
            config: "{}".to_owned(),
            created_at: Some(now),
            ..StoredConnector::default()
        };
        self.inner
            .connectors
            .put(&stored, now)
            .await
            .map_err(|e| e.to_string())
    }

    async fn put_gmail_cursor(&self, account: &str, history: Option<&str>) {
        let id = format!("gmail:{account}");
        let written = match history {
            Some(history) => {
                let cursor = serde_json::to_string(&GmailCursor::new(history)).unwrap_or_default();
                self.inner
                    .connectors
                    .put_cursor(&id, &cursor, self.now())
                    .await
            }
            None => self.inner.connectors.delete_cursor(&id).await.map(drop),
        };
        if let Err(error) = written {
            tracing::warn!(%error, connection = %id, "a Gmail cursor wasn't kept");
        }
    }
}

impl MailAuth for ConnectionService {
    fn accounts(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async move {
            self.migrate_legacy().await;
            let mut accounts: Vec<String> = self
                .inner
                .connectors
                .list()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.connector == "gmail")
                .filter_map(|c| c.id.strip_prefix("gmail:").map(str::to_owned))
                .collect();
            accounts.sort();
            accounts
        })
    }

    fn token<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            self.inner
                .broker
                .access_token(&format!("gmail:{account}"))
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn cursor<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            let raw = self
                .inner
                .connectors
                .cursor(&format!("gmail:{account}"))
                .await
                .ok()
                .flatten()?;
            serde_json::from_str::<GmailCursor>(&raw)
                .ok()
                .map(|c| c.history_id)
                .filter(|h| !h.is_empty())
        })
    }

    fn set_cursor<'a>(&'a self, account: &'a str, history: Option<&'a str>) -> BoxFuture<'a, ()> {
        Box::pin(self.put_gmail_cursor(account, history))
    }
}

impl crate::services::messaging::slack::SlackPoster for ConnectionService {
    fn post<'a>(
        &'a self,
        short: &'a str,
        token: &'a str,
        channel: &'a str,
        text: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            use opensecond_connector_core::{ActionConnector as _, ActionRequest};
            use opensecond_connector_slack::{
                SlackConnector, SlackConnectorConfig, SlackTargetConfig,
            };

            let tenant = TenantKey::owner(format!("slack:{short}"));
            let config = SlackConnectorConfig::new()
                .with_api_base_url(&self.inner.broker.endpoints().slack_api)
                .with_tenant_target(
                    tenant.clone(),
                    SlackTargetConfig::new(short, Vec::<String>::new()),
                );
            let connector = SlackConnector::new(config).map_err(|e| e.to_string())?;
            let secrets = SlackToken {
                vault: self.inner.broker.vault().clone(),
                fallback: token.to_owned(),
            };
            let request = ActionRequest::new(
                tenant,
                format!("slack-send-{}", self.now().as_nanosecond()),
                "post_message",
                serde_json::json!({ "channel": channel, "text": text, "mrkdwn": false }),
            );
            connector
                .execute(&request, &secrets)
                .await
                .map(drop)
                .map_err(|e| slack_code(&e.message))
        })
    }
}

/// Slack's own error code in a connector error's words (`channel_not_found`), else the words.
fn slack_code(message: &str) -> String {
    let mut parts = message.split('`');
    match (parts.next(), parts.next()) {
        (Some(_), Some(code)) if !code.is_empty() => code.to_owned(),
        _ => message.to_owned(),
    }
}

/// A workspace's token: the vault's, else the one the messaging area read.
#[derive(Debug)]
struct SlackToken {
    vault: super::vault::ConnectionVault,
    fallback: String,
}

impl opensecond_connector_core::SecretStore for SlackToken {
    fn get_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<String, opensecond_connector_core::SecretError>> {
        Box::pin(async move {
            match self.vault.get(&tenant.connection_id, key).await {
                Ok(Some(token)) if !token.is_empty() => Ok(token),
                _ if !self.fallback.is_empty() => Ok(self.fallback.clone()),
                _ => Err(opensecond_connector_core::SecretError::NotFound {
                    tenant: tenant.clone(),
                    key: key.to_owned(),
                }),
            }
        })
    }

    fn put_secret<'a>(
        &'a self,
        _: &'a TenantKey,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<(), opensecond_connector_core::SecretError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn delete_secret<'a>(
        &'a self,
        _: &'a TenantKey,
        _: &'a str,
    ) -> BoxFuture<'a, Result<(), opensecond_connector_core::SecretError>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slack_s_code_is_read_from_the_connector_s_words() {
        assert_eq!(
            super::slack_code("Slack chat.postMessage permanent error `channel_not_found`"),
            "channel_not_found"
        );
        assert_eq!(super::slack_code("transport error"), "transport error");
    }
}
