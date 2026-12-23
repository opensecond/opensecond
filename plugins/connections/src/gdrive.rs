//! Google Drive (`google-drive:<account>`): upstream folder discovery, folder `scope`
//! enforcement, and `ConnectionGate`-protected read, search, create, update, share, and trash
//! actions.

use crate::host::StoredConnector;
use opensecond_api::connections::ConnectionDiscovery;
use opensecond_connector_core::{
    ActionConnector as _, ActionReceipt, ActionRequest, DiscoveryConnector as _, RetryDirective,
    SecretStore, TenantKey,
};
use opensecond_connector_google_drive::{
    FOLDER_MIME_TYPE, GoogleDriveConnector, GoogleDriveConnectorConfig, GoogleDriveTargetConfig,
};
use opensecond_core::SpaceId;
use serde_json::{Value, json};

use crate::auth::ConnectorConfig;
use crate::catalog::Source;
use crate::service::{ConnectionError, ConnectionService, discovery_to_api};

/// Validates a Google Drive folder `scope` (`{"folders": [...]}` or `[...]`, or `null`).
///
/// # Errors
///
/// [`ConnectionError::Invalid`] if the scope shape or entries are invalid.
pub(crate) fn validate_gdrive_scope(scope: &Value) -> Result<(), ConnectionError> {
    let mut target = GoogleDriveTargetConfig::new();
    target
        .apply_scope(scope)
        .map_err(|err| ConnectionError::Invalid(err.to_string()))
}

fn looks_like_drive_id(raw: &str) -> bool {
    raw.len() >= 10
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn file_in_scope(file: &Value, allowed: &[String]) -> bool {
    if let Some(id) = file.get("id").and_then(Value::as_str)
        && allowed.iter().any(|a| a == id)
    {
        return true;
    }
    file.get("parents")
        .and_then(Value::as_array)
        .is_some_and(|parents| {
            parents
                .iter()
                .filter_map(Value::as_str)
                .any(|parent| allowed.iter().any(|a| a == parent))
        })
}

fn is_write_action(action: &str) -> bool {
    matches!(
        action,
        "create_doc" | "update_doc" | "share_file" | "trash_file"
    )
}

impl ConnectionService {
    async fn gdrive_target(
        &self,
        id: &str,
    ) -> Result<(StoredConnector, GoogleDriveConnector, Vec<String>), String> {
        let stored = self
            .inner
            .storage
            .connector_get(id)
            .await
            .map_err(|err| err.to_string())?
            .filter(|s| s.connector == "google-drive")
            .ok_or_else(|| format!("There is no Google Drive connection {id}."))?;
        let state = self
            .inner
            .storage
            .state(id)
            .await
            .map_err(|err| err.to_string())?;
        let scope_val = state
            .as_ref()
            .and_then(|s| s.scope.as_deref())
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        let (connector, folders) = self.build_gdrive_connector(&stored, scope_val.as_ref())?;
        Ok((stored, connector, folders))
    }

    fn build_gdrive_connector(
        &self,
        stored: &StoredConnector,
        scope: Option<&Value>,
    ) -> Result<(GoogleDriveConnector, Vec<String>), String> {
        let tenant = TenantKey::owner(stored.id.clone());
        let mut target = GoogleDriveTargetConfig::new();
        if let Some(scope) = scope {
            target.apply_scope(scope).map_err(|err| err.to_string())?;
        }
        let folders = target.folders.clone();
        let endpoints = self.inner.broker.endpoints();
        let config = GoogleDriveConnectorConfig::new()
            .with_api_base_url(&endpoints.drive_api)
            .with_upload_base_url(&endpoints.drive_upload_api)
            .with_tenant_target(tenant, target);
        let connector = GoogleDriveConnector::new(config).map_err(|err| err.to_string())?;
        Ok((connector, folders))
    }

    /// Runs read-only Google Drive folder discovery for `stored`.
    pub(crate) async fn discover_gdrive(
        &self,
        stored: &StoredConnector,
        paused: bool,
    ) -> (Option<ConnectionDiscovery>, bool) {
        let cached = ConnectorConfig::of(stored).discovery;
        if stored.auth != "connected" || paused {
            return (cached, false);
        }
        let Ok((_, connector, _)) = self.gdrive_target(&stored.id).await else {
            return (cached, false);
        };
        let tenant = TenantKey::owner(stored.id.clone());
        let secrets = self.token_secrets();
        match connector.discover(&tenant, &secrets).await {
            Ok(summary) => (Some(discovery_to_api(summary)), false),
            Err(err) if err.directive == RetryDirective::AuthExpired => {
                self.inner
                    .broker
                    .mark(stored, "expired", Some(err.message))
                    .await;
                (None, true)
            }
            Err(_) => (cached, false),
        }
    }

    /// Resolves which Google Drive connection a tool call targets.
    pub(crate) async fn resolve_gdrive(
        &self,
        explicit: Option<&str>,
        space: SpaceId,
    ) -> Option<Source> {
        if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            let account = raw.strip_prefix("google-drive:").unwrap_or(raw);
            if account.is_empty() {
                return None;
            }
            return Some(Source::GoogleDrive(account.to_owned()));
        }
        let connectors = self.inner.storage.connector_list().await.ok()?;
        let mut fallback: Option<Source> = None;
        for stored in connectors {
            if stored.connector != "google-drive" {
                continue;
            }
            let Some(source) = Source::of(&stored.id) else {
                continue;
            };
            if fallback.is_none() {
                fallback = Some(source.clone());
            }
            let paused = self
                .inner
                .storage
                .state(&stored.id)
                .await
                .ok()
                .flatten()
                .is_some_and(|s| s.paused_at.is_some());
            if stored.auth == "connected"
                && !paused
                && self.usable(&source, space).await.unwrap_or(false)
            {
                return Some(source);
            }
        }
        fallback
    }

    async fn resolve_allowed_folder_ids(
        &self,
        stored: &StoredConnector,
        connector: &GoogleDriveConnector,
        tenant: &TenantKey,
        folders: &[String],
        secrets: &dyn SecretStore,
    ) -> Result<Vec<String>, String> {
        let summary = match connector.discover(tenant, secrets).await {
            Ok(summary) => summary,
            Err(err) => return Err(self.handle_gdrive_error(stored, err).await),
        };
        let mut allowed = Vec::new();
        for entry in folders {
            let mut matched = false;
            for item in &summary.items {
                if (item.external_id == *entry || item.title == *entry)
                    && !allowed.contains(&item.external_id)
                {
                    allowed.push(item.external_id.clone());
                    matched = true;
                }
            }
            if !matched && looks_like_drive_id(entry) {
                let req = ActionRequest::new(
                    tenant.clone(),
                    format!("gdrive-scope-{}", self.next_idempotency_suffix()),
                    "get_file",
                    json!({ "file_id": entry }),
                );
                if let Ok(receipt) = connector.execute(&req, secrets).await
                    && let Some(file) = receipt.metadata.get("file")
                    && file.get("mime_type").and_then(Value::as_str) == Some(FOLDER_MIME_TYPE)
                    && file.get("trashed").and_then(Value::as_bool) != Some(true)
                    && !allowed.contains(entry)
                {
                    allowed.push(entry.clone());
                }
            }
        }
        if allowed.is_empty() {
            return Err(format!(
                "None of {}'s scoped folders ({}) were found.",
                stored.id,
                folders.join(", ")
            ));
        }
        Ok(allowed)
    }

    /// Executes a `GoogleDriveConnector` action, enforcing connection write scope and folder scope.
    ///
    /// # Errors
    ///
    /// Returns an error string if the connection lacks write scope, the target is outside the
    /// configured folder scope, or Drive returns an error.
    pub(crate) async fn gdrive_execute(
        &self,
        id: &str,
        action: &str,
        mut payload: Value,
    ) -> Result<String, String> {
        let (stored, connector, folders) = self.gdrive_target(id).await?;
        if is_write_action(action) && !ConnectorConfig::of(&stored).send {
            return Err(format!(
                "{id} was connected read-only (drive.readonly). Reconnect with write access to \
                 modify or share Drive files."
            ));
        }
        let tenant = TenantKey::owner(stored.id.clone());
        let secrets = self.token_secrets();

        let allowed_folders = if folders.is_empty() {
            None
        } else {
            Some(
                self.resolve_allowed_folder_ids(&stored, &connector, &tenant, &folders, &secrets)
                    .await?,
            )
        };

        if let Some(allowed) = &allowed_folders {
            match action {
                "list_files" | "search_files" => {
                    if let Some(folder_id) = payload.get("folder_id").and_then(Value::as_str) {
                        if !allowed.iter().any(|a| a == folder_id) {
                            return Err(format!(
                                "Folder `{folder_id}` is outside {id}'s configured scope."
                            ));
                        }
                    } else if allowed.len() == 1 {
                        payload["folder_id"] = Value::String(allowed[0].clone());
                    }
                }
                "create_doc" => {
                    let requested = payload
                        .get("folder_id")
                        .or_else(|| payload.get("parent_id"))
                        .and_then(Value::as_str);
                    if let Some(folder_id) = requested {
                        if !allowed.iter().any(|a| a == folder_id) {
                            return Err(format!(
                                "Folder `{folder_id}` is outside {id}'s configured scope."
                            ));
                        }
                    } else {
                        payload["folder_id"] = Value::String(allowed[0].clone());
                    }
                }
                "read_file" | "update_doc" | "share_file" | "trash_file" => {
                    let file_id = payload
                        .get("file_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let check_req = ActionRequest::new(
                        tenant.clone(),
                        format!("gdrive-check-{}", self.next_idempotency_suffix()),
                        "get_file",
                        json!({ "file_id": file_id }),
                    );
                    let check = match connector.execute(&check_req, &secrets).await {
                        Ok(receipt) => receipt,
                        Err(err) => return Err(self.handle_gdrive_error(&stored, err).await),
                    };
                    let in_scope = check
                        .metadata
                        .get("file")
                        .is_some_and(|file| file_in_scope(file, allowed));
                    if !in_scope {
                        return Err(format!(
                            "File `{file_id}` is outside {id}'s configured folder scope."
                        ));
                    }
                }
                _ => {}
            }
        }

        let key = format!("gdrive-{action}-{}", self.next_idempotency_suffix());
        let request = ActionRequest::new(tenant, key, action, payload);
        let mut receipt = match connector.execute(&request, &secrets).await {
            Ok(receipt) => receipt,
            Err(err) => return Err(self.handle_gdrive_error(&stored, err).await),
        };
        if let Some(allowed) = &allowed_folders
            && matches!(action, "list_files" | "search_files")
        {
            filter_receipt_files(&mut receipt, allowed);
        }
        serde_json::to_string_pretty(&receipt.metadata).map_err(|e| e.to_string())
    }

    async fn handle_gdrive_error(
        &self,
        stored: &StoredConnector,
        err: opensecond_connector_core::ConnectorError,
    ) -> String {
        if err.directive == RetryDirective::AuthExpired {
            self.inner
                .broker
                .mark(stored, "expired", Some(err.message.clone()))
                .await;
        }
        err.message
    }
}

fn filter_receipt_files(receipt: &mut ActionReceipt, allowed: &[String]) {
    let Some(Value::Array(files)) = receipt.metadata.get_mut("files") else {
        return;
    };
    files.retain(|file| file_in_scope(file, allowed));
    let count = files.len();
    receipt
        .metadata
        .insert("count".to_owned(), Value::from(count));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_validation_and_file_parent_filtering() {
        assert!(validate_gdrive_scope(&json!({ "folders": ["Receipts"] })).is_ok());
        assert!(validate_gdrive_scope(&json!(["1AbCdEfGhIjK"])).is_ok());
        assert!(validate_gdrive_scope(&Value::Null).is_ok());
        assert!(validate_gdrive_scope(&json!("Receipts")).is_err());

        let allowed = vec!["folder-a".to_owned()];
        assert!(file_in_scope(
            &json!({ "id": "f1", "parents": ["folder-a"] }),
            &allowed
        ));
        assert!(!file_in_scope(
            &json!({ "id": "f2", "parents": ["folder-b"] }),
            &allowed
        ));
        assert!(file_in_scope(
            &json!({ "id": "folder-a", "parents": ["root"] }),
            &allowed
        ));
    }
}
