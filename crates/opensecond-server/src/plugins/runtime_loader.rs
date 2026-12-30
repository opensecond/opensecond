//! Hot-reloadable filesystem loader for drop-in runtime extensions (`manifest.json` + optional
//! declarative Tier-1 `view.json`).
//!
//! Scans [`DEFAULT_RUNTIME_EXTENSIONS_ENV`] (or `<home>/.opensecond/extensions`) on startup and
//! on demand via [`RuntimeExtensionLoader::reload`] without restarting the server. Missing
//! directories yield an empty list and never fail boot. Every manifest and view file is bounded,
//! path-canonicalized inside its own extension directory (blocking traversal and symlink escapes),
//! validated against strict identifier and JSON-depth rules, and isolated so malformed entries
//! surface as `"degraded"` without affecting healthy siblings.

use std::collections::{BTreeMap, HashSet};
use std::io::{ErrorKind, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::plugins::external::ssrf::{build_loopback_client, validate_loopback_base_url};

/// Environment variable overriding the drop-in runtime extensions directory.
pub const DEFAULT_RUNTIME_EXTENSIONS_ENV: &str = "OPENSECOND_EXTENSIONS_DIR";

/// Maximum accepted `manifest.json` file size (`64 KiB`).
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;

/// Maximum accepted declarative view JSON file size (`64 KiB`).
pub const MAX_VIEW_BYTES: usize = 64 * 1024;

/// Maximum allowed nesting depth for declarative view JSON documents.
pub const MAX_VIEW_DEPTH: usize = 16;

const DEFAULT_VIEW_FILENAME: &str = "view.json";
const SOURCE_RUNTIME: &str = "runtime";
pub(crate) const HEALTH_HEALTHY: &str = "healthy";
const HEALTH_DEGRADED: &str = "degraded";

fn default_enabled() -> bool {
    true
}

/// Declarative UI slot contribution declared inside a runtime extension's `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeUiSlotDecl {
    /// Host anchor slot name (for example `sidebar.section` or `chat.rightRail`).
    pub slot: String,
    /// Extension-unique identifier for this slot contribution.
    pub slot_id: String,
    /// Display title shown by host shells.
    pub title: String,
    /// Ordering hint relative to sibling slots.
    #[serde(default)]
    pub priority: i32,
}

/// On-disk `manifest.json` schema for a drop-in runtime extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExtensionManifest {
    /// Unique extension identifier matching `^[a-z][a-z0-9_-]{1,31}$`.
    pub id: String,
    /// Human-readable extension name.
    pub name: String,
    /// Extension version string.
    pub version: String,
    /// Short description shown in extension lists.
    #[serde(default)]
    pub description: String,
    /// Declared capability names.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Declarative UI slots contributed by this extension.
    #[serde(default)]
    pub ui_slots: Vec<RuntimeUiSlotDecl>,
    /// Optional single filename for the declarative view document (defaults to `view.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_file: Option<String>,
    /// Optional loopback-only HTTP(S) MCP endpoint (`127.0.0.1`, `[::1]`, or `localhost`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_url: Option<String>,
    /// Whether the extension is enabled (defaults to `true`).
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

/// Runtime extension summary returned by `/api/plugins/runtime` and `/api/plugins/runtime/reload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExtensionEntry {
    /// Unique extension identifier.
    pub id: String,
    /// Human-readable extension name.
    pub name: String,
    /// Extension version string.
    pub version: String,
    /// Short description of the extension.
    pub description: String,
    /// Hosting source identifier (always `"runtime"`).
    pub source: String,
    /// Whether the extension is enabled.
    pub enabled: bool,
    /// Declared capability names.
    pub capabilities: Vec<String>,
    /// Declarative UI slots contributed by this extension.
    pub ui_slots: Vec<RuntimeUiSlotDecl>,
    /// Whether a valid declarative Tier-1 JSON view document is loaded.
    pub has_view: bool,
    /// Validated loopback-only MCP URL, if declared and accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_url: Option<String>,
    /// Health status (`"healthy"` or `"degraded"`).
    pub health_status: String,
    /// Diagnostic detail when `health_status` is `"degraded"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_detail: Option<String>,
}

/// Response body listing the scanned directory and discovered runtime extensions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExtensionsPage {
    /// Filesystem directory scanned for drop-in runtime extensions.
    pub directory: String,
    /// Discovered runtime extension entries sorted deterministically.
    pub extensions: Vec<RuntimeExtensionEntry>,
}

#[derive(Debug, Default)]
struct RuntimeLoaderState {
    entries: Vec<RuntimeExtensionEntry>,
    views: BTreeMap<String, Value>,
}

/// Thread-safe, hot-reloadable loader for drop-in runtime extensions on disk.
#[derive(Clone, Debug)]
pub struct RuntimeExtensionLoader {
    root_dir: PathBuf,
    state: Arc<RwLock<RuntimeLoaderState>>,
    mcp_client: Arc<OnceLock<Result<Client, String>>>,
}

/// Resolves the default runtime extensions directory from `OPENSECOND_EXTENSIONS_DIR`, falling
/// back to `<home>/.opensecond/extensions` via `HOME` or `USERPROFILE`.
#[must_use]
pub fn default_extensions_dir() -> PathBuf {
    if let Some(raw) = std::env::var_os(DEFAULT_RUNTIME_EXTENSIONS_ENV)
        && !raw.is_empty()
    {
        return PathBuf::from(raw);
    }
    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join(".opensecond").join("extensions");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
        return PathBuf::from(home).join(".opensecond").join("extensions");
    }
    PathBuf::from(".opensecond").join("extensions")
}

impl RuntimeExtensionLoader {
    /// Creates a loader rooted at `root_dir` and performs an initial safe scan.
    ///
    /// If `root_dir` does not exist yet, the loader starts cleanly with an empty list.
    #[must_use]
    pub fn new(root_dir: PathBuf) -> Self {
        let initial = scan_root(&root_dir);
        Self {
            root_dir,
            state: Arc::new(RwLock::new(initial)),
            mcp_client: Arc::new(OnceLock::new()),
        }
    }

    /// Returns a lazily initialized loopback-only HTTP client for runtime extension MCP calls.
    ///
    /// Pins `localhost` to loopback addresses, disables redirects and proxies, and bounds each
    /// request to [`crate::plugins::runtime_mcp::RUNTIME_MCP_TIMEOUT`].
    ///
    /// # Errors
    ///
    /// Returns a diagnostic message if the underlying HTTP/TLS client cannot be constructed.
    pub fn mcp_client(&self) -> Result<&Client, String> {
        self.mcp_client
            .get_or_init(|| {
                build_loopback_client(crate::plugins::runtime_mcp::RUNTIME_MCP_TIMEOUT)
                    .map_err(|err| err.to_string())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Creates a loader using [`default_extensions_dir`].
    #[must_use]
    pub fn default_from_env() -> Self {
        Self::new(default_extensions_dir())
    }

    /// Returns the currently loaded runtime extensions page.
    #[must_use]
    pub fn list(&self) -> RuntimeExtensionsPage {
        let state = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        RuntimeExtensionsPage {
            directory: self.root_dir.to_string_lossy().into_owned(),
            extensions: state.entries.clone(),
        }
    }

    /// Returns the validated declarative Tier-1 JSON view document for `id`, if present.
    #[must_use]
    pub fn view_document(&self, id: &str) -> Option<Value> {
        if !is_valid_runtime_id(id) {
            return None;
        }
        let state = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.views.get(id).cloned()
    }

    /// Re-scans the configured extensions directory on disk and swaps the in-memory snapshot.
    #[must_use]
    pub fn reload(&self) -> RuntimeExtensionsPage {
        let next = scan_root(&self.root_dir);
        let page = RuntimeExtensionsPage {
            directory: self.root_dir.to_string_lossy().into_owned(),
            extensions: next.entries.clone(),
        };
        let mut state = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *state = next;
        page
    }
}

/// Validates strict runtime extension IDs matching `^[a-z][a-z0-9_-]{1,31}$`.
pub(crate) fn is_valid_runtime_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if !(2..=32).contains(&bytes.len()) {
        return false;
    }
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    first.is_ascii_lowercase()
        && rest.iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_' || *byte == b'-'
        })
}

/// Rejects traversal, path separators, absolute paths, and control characters in `view_file`.
fn is_safe_view_filename(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    if name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let path = Path::new(name);
    !path.is_absolute()
        && path.components().count() == 1
        && matches!(path.components().next(), Some(Component::Normal(_)))
}

fn canonicalize_within(base: &Path, candidate: &Path) -> Result<PathBuf, String> {
    let canonical =
        std::fs::canonicalize(candidate).map_err(|err| format!("cannot resolve path: {err}"))?;
    if !canonical.starts_with(base) || canonical == base {
        return Err("path escapes allowed directory".to_owned());
    }
    Ok(canonical)
}

fn read_bounded_file(path: &Path, max_bytes: usize, label: &str) -> Result<Vec<u8>, String> {
    let pre_meta =
        std::fs::metadata(path).map_err(|err| format!("failed to stat {label}: {err}"))?;
    if !pre_meta.is_file() {
        return Err(format!("{label} is not a regular file"));
    }
    let file = std::fs::File::open(path).map_err(|err| format!("failed to open {label}: {err}"))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("failed to stat {label}: {err}"))?;
    if !meta.is_file() {
        return Err(format!("{label} is not a regular file"));
    }
    let limit_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if meta.len() > limit_u64 {
        return Err(format!("{label} exceeds {max_bytes} byte limit"));
    }
    let mut buf = Vec::new();
    let take_limit = limit_u64.saturating_add(1);
    file.take(take_limit)
        .read_to_end(&mut buf)
        .map_err(|err| format!("failed to read {label}: {err}"))?;
    if buf.len() > max_bytes {
        return Err(format!("{label} exceeds {max_bytes} byte limit"));
    }
    Ok(buf)
}

fn json_exceeds_depth(value: &Value, max_depth: usize) -> bool {
    fn walk(current: &Value, depth: usize, max_depth: usize) -> bool {
        if depth > max_depth {
            return true;
        }
        match current {
            Value::Array(items) => items.iter().any(|item| walk(item, depth + 1, max_depth)),
            Value::Object(map) => map.values().any(|item| walk(item, depth + 1, max_depth)),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
        }
    }
    walk(value, 1, max_depth)
}

const VALID_SLOT_KINDS: &[&str] = &[
    "tab_bar",
    "sidebar_section",
    "right_rail",
    "settings_panel",
    "task_badge",
    "command_palette",
    "chat_message_action",
    "chat_header_action",
    "composer_action",
];

const VALID_VIEW_NODE_KINDS: &[&str] = &[
    "section",
    "kpi_grid",
    "metric_row",
    "toggle_row",
    "list_row",
    "action_row",
    "notice",
    "field",
];

fn validate_view_nodes(nodes: &[Value]) -> Result<(), String> {
    for node in nodes {
        let Some(map) = node.as_object() else {
            return Err("view node must be an object with a string 'kind'".to_owned());
        };
        let Some(kind) = map.get("kind").and_then(Value::as_str) else {
            return Err("view node must be an object with a string 'kind'".to_owned());
        };
        if !VALID_VIEW_NODE_KINDS.contains(&kind) {
            return Err(format!("unsupported view node kind '{kind}'"));
        }
        if kind == "section" {
            let Some(children) = map.get("children").and_then(Value::as_array) else {
                return Err("section view node must contain an array 'children'".to_owned());
            };
            validate_view_nodes(children)?;
        }
    }
    Ok(())
}

fn validate_view_document(value: &Value) -> Result<(), String> {
    if json_exceeds_depth(value, MAX_VIEW_DEPTH) {
        return Err(format!(
            "view JSON exceeds maximum nesting depth of {MAX_VIEW_DEPTH}"
        ));
    }
    let Some(obj) = value.as_object() else {
        return Err("view document must be a JSON object".to_owned());
    };
    let has_id = obj
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    if !has_id {
        return Err("view document must contain a non-empty string 'id'".to_owned());
    }
    let has_title = obj
        .get("title")
        .and_then(Value::as_str)
        .is_some_and(|title| !title.is_empty());
    if !has_title {
        return Err("view document must contain a non-empty string 'title'".to_owned());
    }
    let Some(nodes) = obj.get("nodes").and_then(Value::as_array) else {
        return Err("view document must contain an array 'nodes'".to_owned());
    };
    validate_view_nodes(nodes)
}

fn degraded_stub(id: String, detail: String) -> RuntimeExtensionEntry {
    RuntimeExtensionEntry {
        name: id.clone(),
        id,
        version: "0.0.0".to_owned(),
        description: String::new(),
        source: SOURCE_RUNTIME.to_owned(),
        enabled: false,
        capabilities: Vec::new(),
        ui_slots: Vec::new(),
        has_view: false,
        mcp_url: None,
        health_status: HEALTH_DEGRADED.to_owned(),
        health_detail: Some(detail),
    }
}

fn scan_root(root_dir: &Path) -> RuntimeLoaderState {
    let mut state = RuntimeLoaderState::default();
    let canonical_root = match std::fs::canonicalize(root_dir) {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::NotFound => return state,
        Err(err) => {
            tracing::warn!(
                dir = %root_dir.display(),
                error = %err,
                "cannot resolve runtime extensions directory"
            );
            return state;
        }
    };

    let read_dir = match std::fs::read_dir(&canonical_root) {
        Ok(iter) => iter,
        Err(err) => {
            tracing::warn!(
                dir = %canonical_root.display(),
                error = %err,
                "cannot read runtime extensions directory"
            );
            return state;
        }
    };

    let mut dir_entries: Vec<(String, PathBuf)> = Vec::new();
    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        dir_entries.push((name, entry.path()));
    }
    dir_entries.sort_by(|left, right| left.0.cmp(&right.0));

    let mut seen_ids = HashSet::new();
    for (dir_name, entry_path) in dir_entries {
        let canonical_entry = match canonicalize_within(&canonical_root, &entry_path) {
            Ok(path) => path,
            Err(reason) => {
                tracing::warn!(
                    entry = %dir_name,
                    %reason,
                    "skipping runtime extension entry outside root"
                );
                continue;
            }
        };
        if !canonical_entry.is_dir() {
            continue;
        }
        let Some((entry, view_doc)) = scan_extension_dir(&dir_name, &canonical_entry) else {
            continue;
        };
        if !seen_ids.insert(entry.id.clone()) {
            tracing::warn!(
                id = %entry.id,
                entry = %dir_name,
                "skipping duplicate runtime extension id"
            );
            continue;
        }
        if let Some(doc) = view_doc {
            state.views.insert(entry.id.clone(), doc);
        }
        state.entries.push(entry);
    }

    state.entries.sort_by(|left, right| left.id.cmp(&right.id));
    state
}

fn load_manifest(canonical_entry: &Path) -> Result<Option<RuntimeExtensionManifest>, String> {
    let manifest_path = canonical_entry.join("manifest.json");
    match std::fs::symlink_metadata(&manifest_path) {
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("manifest unreadable: {err}")),
    }

    let canonical_manifest = canonicalize_within(canonical_entry, &manifest_path)
        .map_err(|reason| format!("manifest rejected: {reason}"))?;
    let manifest_bytes =
        read_bounded_file(&canonical_manifest, MAX_MANIFEST_BYTES, "manifest.json")?;
    let manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| format!("invalid manifest JSON: {err}"))?;
    Ok(Some(manifest))
}

fn scan_extension_dir(
    dir_name: &str,
    canonical_entry: &Path,
) -> Option<(RuntimeExtensionEntry, Option<Value>)> {
    let manifest = match load_manifest(canonical_entry) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => return None,
        Err(reason) => {
            return is_valid_runtime_id(dir_name)
                .then(|| (degraded_stub(dir_name.to_owned(), reason), None));
        }
    };

    if !is_valid_runtime_id(&manifest.id) {
        let fallback_id = if is_valid_runtime_id(dir_name) {
            dir_name.to_owned()
        } else {
            tracing::warn!(
                entry = %dir_name,
                id = %manifest.id,
                "skipping runtime extension with invalid id"
            );
            return None;
        };
        return Some((
            degraded_stub(
                fallback_id,
                format!(
                    "invalid extension id '{}'; expected ^[a-z][a-z0-9_-]{{1,31}}$",
                    manifest.id
                ),
            ),
            None,
        ));
    }

    let mut errors: Vec<String> = Vec::new();
    for slot in &manifest.ui_slots {
        if !VALID_SLOT_KINDS.contains(&slot.slot.as_str()) {
            errors.push(format!(
                "rejected uiSlot '{}': unknown slot kind",
                slot.slot
            ));
        }
    }
    let validated_mcp_url =
        manifest
            .mcp_url
            .as_deref()
            .and_then(|raw| match validate_loopback_base_url(raw) {
                Ok(parsed) => Some(parsed.into()),
                Err(err) => {
                    errors.push(format!("rejected mcpUrl: {err}"));
                    None
                }
            });

    let loaded_view = match load_view_file(canonical_entry, manifest.view_file.as_deref()) {
        Ok(doc) => doc,
        Err(reason) => {
            errors.push(reason);
            None
        }
    };

    let (health_status, health_detail) = if errors.is_empty() {
        (HEALTH_HEALTHY.to_owned(), None)
    } else {
        (HEALTH_DEGRADED.to_owned(), Some(errors.join("; ")))
    };

    // Never expose views for disabled or degraded extensions.
    let view_doc = if manifest.enabled && errors.is_empty() {
        loaded_view
    } else {
        None
    };

    let entry = RuntimeExtensionEntry {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        source: SOURCE_RUNTIME.to_owned(),
        enabled: manifest.enabled,
        capabilities: manifest.capabilities,
        ui_slots: manifest.ui_slots,
        has_view: view_doc.is_some(),
        mcp_url: validated_mcp_url,
        health_status,
        health_detail,
    };
    Some((entry, view_doc))
}

fn load_view_file(canonical_entry: &Path, declared: Option<&str>) -> Result<Option<Value>, String> {
    let explicit = declared.is_some();
    let filename = declared.unwrap_or(DEFAULT_VIEW_FILENAME);
    if !is_safe_view_filename(filename) {
        return Err(format!("rejected viewFile '{filename}': invalid filename"));
    }

    let candidate = canonical_entry.join(filename);
    match std::fs::symlink_metadata(&candidate) {
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return if explicit {
                Err(format!("declared viewFile '{filename}' not found"))
            } else {
                Ok(None)
            };
        }
        Err(err) => return Err(format!("cannot stat viewFile '{filename}': {err}")),
    }

    let canonical_view = canonicalize_within(canonical_entry, &candidate)
        .map_err(|reason| format!("rejected viewFile '{filename}': {reason}"))?;
    let bytes = read_bounded_file(&canonical_view, MAX_VIEW_BYTES, filename)?;
    let doc: Value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("invalid view JSON in '{filename}': {err}"))?;
    validate_view_document(&doc)?;
    Ok(Some(doc))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    #[test]
    fn missing_directory_returns_empty_without_failing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let loader = RuntimeExtensionLoader::new(missing.clone());
        let page = loader.list();
        assert_eq!(page.directory, missing.to_string_lossy());
        assert_eq!(page.extensions.len(), 0);
        assert!(loader.view_document("hello-world").is_none());
    }

    #[test]
    fn loads_valid_drop_in_manifest_and_view_and_reloads_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let ext_dir = dir.path().join("hello-world");
        write_file(
            &ext_dir.join("manifest.json"),
            &json!({
                "id": "hello-world",
                "name": "Hello World",
                "version": "1.0.0",
                "description": "Demo runtime extension",
                "capabilities": ["ui_slots"],
                "uiSlots": [
                    {
                        "slot": "sidebar_section",
                        "slotId": "hello-panel",
                        "title": "Hello",
                        "priority": 10
                    }
                ],
                "mcpUrl": "http://127.0.0.1:43210/mcp"
            })
            .to_string(),
        );
        write_file(
            &ext_dir.join("view.json"),
            &json!({
                "id": "hello-world",
                "title": "Hello World",
                "nodes": [
                    { "kind": "notice", "tone": "neutral", "title": "Status", "body": "Loaded dynamically." }
                ]
            })
            .to_string(),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let page = loader.list();
        assert_eq!(page.extensions.len(), 1);
        let entry = &page.extensions[0];
        assert_eq!(entry.id, "hello-world");
        assert_eq!(entry.source, "runtime");
        assert!(entry.enabled);
        assert!(entry.has_view);
        assert_eq!(entry.health_status, "healthy");
        assert_eq!(entry.health_detail, None);
        assert_eq!(entry.mcp_url.as_deref(), Some("http://127.0.0.1:43210/mcp"));

        let view = loader.view_document("hello-world").unwrap();
        assert_eq!(view["title"], "Hello World");

        std::fs::remove_dir_all(&ext_dir).unwrap();
        let reloaded = loader.reload();
        assert_eq!(reloaded.extensions.len(), 0);
        assert!(loader.view_document("hello-world").is_none());
    }

    #[test]
    fn rejects_path_traversal_and_symlink_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_file(
            &outside.path().join("secret.json"),
            &json!({ "id": "secret", "title": "Secret", "nodes": [] }).to_string(),
        );

        let traversal_dir = dir.path().join("traversal-ext");
        write_file(
            &traversal_dir.join("manifest.json"),
            &json!({
                "id": "traversal-ext",
                "name": "Traversal",
                "version": "1.0.0",
                "viewFile": "../secret.json"
            })
            .to_string(),
        );

        #[cfg(unix)]
        {
            let symlink_dir = dir.path().join("symlink-ext");
            write_file(
                &symlink_dir.join("manifest.json"),
                &json!({
                    "id": "symlink-ext",
                    "name": "Symlink",
                    "version": "1.0.0"
                })
                .to_string(),
            );
            std::os::unix::fs::symlink(
                outside.path().join("secret.json"),
                symlink_dir.join("view.json"),
            )
            .unwrap();
        }

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let page = loader.list();

        let traversal = page
            .extensions
            .iter()
            .find(|item| item.id == "traversal-ext")
            .unwrap();
        assert_eq!(traversal.health_status, "degraded");
        assert!(!traversal.has_view);
        assert!(loader.view_document("traversal-ext").is_none());

        #[cfg(unix)]
        {
            let symlink = page
                .extensions
                .iter()
                .find(|item| item.id == "symlink-ext")
                .unwrap();
            assert_eq!(symlink.health_status, "degraded");
            assert!(!symlink.has_view);
            assert!(loader.view_document("symlink-ext").is_none());
        }
    }

    #[test]
    fn rejects_non_loopback_mcp_url() {
        let dir = tempfile::tempdir().unwrap();
        let ext_dir = dir.path().join("ssrf-ext");
        write_file(
            &ext_dir.join("manifest.json"),
            &json!({
                "id": "ssrf-ext",
                "name": "SSRF Test",
                "version": "1.0.0",
                "mcpUrl": "http://169.254.169.254/latest/meta-data"
            })
            .to_string(),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let page = loader.list();
        assert_eq!(page.extensions.len(), 1);
        let entry = &page.extensions[0];
        assert_eq!(entry.health_status, "degraded");
        assert!(entry.mcp_url.is_none());
        assert!(
            entry
                .health_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("mcpUrl"))
        );
    }

    #[test]
    fn rejects_view_json_exceeding_max_depth() {
        let dir = tempfile::tempdir().unwrap();
        let ext_dir = dir.path().join("deep-view");
        write_file(
            &ext_dir.join("manifest.json"),
            &json!({
                "id": "deep-view",
                "name": "Deep View",
                "version": "1.0.0"
            })
            .to_string(),
        );

        let mut nested = json!("leaf");
        for _ in 0..=MAX_VIEW_DEPTH {
            nested = json!({ "child": nested });
        }
        write_file(
            &ext_dir.join("view.json"),
            &json!({
                "id": "deep-view",
                "title": "Too Deep",
                "nodes": [nested]
            })
            .to_string(),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let entry = &loader.list().extensions[0];
        assert_eq!(entry.health_status, "degraded");
        assert!(!entry.has_view);
        assert!(
            entry
                .health_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("depth"))
        );
        assert!(loader.view_document("deep-view").is_none());
    }

    #[test]
    fn isolates_malformed_json_from_healthy_siblings() {
        let dir = tempfile::tempdir().unwrap();
        write_file(
            &dir.path().join("broken-ext").join("manifest.json"),
            "{not valid json",
        );
        write_file(
            &dir.path().join("healthy-ext").join("manifest.json"),
            &json!({
                "id": "healthy-ext",
                "name": "Healthy",
                "version": "1.0.0"
            })
            .to_string(),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let page = loader.list();
        assert_eq!(page.extensions.len(), 2);

        let broken = page
            .extensions
            .iter()
            .find(|item| item.id == "broken-ext")
            .unwrap();
        assert_eq!(broken.health_status, "degraded");
        assert!(!broken.has_view);

        let healthy = page
            .extensions
            .iter()
            .find(|item| item.id == "healthy-ext")
            .unwrap();
        assert_eq!(healthy.health_status, "healthy");
        assert!(healthy.enabled);
    }

    #[test]
    fn validates_strict_runtime_ids() {
        assert!(is_valid_runtime_id("ab"));
        assert!(is_valid_runtime_id("hello-world_2"));
        assert!(!is_valid_runtime_id("a"));
        assert!(!is_valid_runtime_id("1abc"));
        assert!(!is_valid_runtime_id("Upper"));
        assert!(!is_valid_runtime_id("has space"));
        assert!(!is_valid_runtime_id(&"a".repeat(33)));
    }

    #[test]
    fn withholds_views_for_disabled_or_degraded_and_rejects_unknown_slot_or_node_kind() {
        let dir = tempfile::tempdir().unwrap();
        let disabled_dir = dir.path().join("disabled-ext");
        write_file(
            &disabled_dir.join("manifest.json"),
            &json!({
                "id": "disabled-ext",
                "name": "Disabled",
                "version": "1.0.0",
                "enabled": false
            })
            .to_string(),
        );
        write_file(
            &disabled_dir.join("view.json"),
            &json!({
                "id": "disabled-ext",
                "title": "Hidden",
                "nodes": [{ "kind": "notice", "tone": "neutral", "title": "Off" }]
            })
            .to_string(),
        );

        let bad_slot_dir = dir.path().join("bad-slot");
        write_file(
            &bad_slot_dir.join("manifest.json"),
            &json!({
                "id": "bad-slot",
                "name": "Bad Slot",
                "version": "1.0.0",
                "uiSlots": [{ "slot": "sidebar.section", "slotId": "s1", "title": "S1" }]
            })
            .to_string(),
        );
        write_file(
            &bad_slot_dir.join("view.json"),
            &json!({
                "id": "bad-slot",
                "title": "Bad Slot View",
                "nodes": [{ "kind": "notice", "tone": "neutral", "title": "Should Not Serve" }]
            })
            .to_string(),
        );

        let bad_node_dir = dir.path().join("bad-node");
        write_file(
            &bad_node_dir.join("manifest.json"),
            &json!({ "id": "bad-node", "name": "Bad Node", "version": "1.0.0" }).to_string(),
        );
        write_file(
            &bad_node_dir.join("view.json"),
            &json!({
                "id": "bad-node",
                "title": "Bad Node View",
                "nodes": [{ "kind": "script", "src": "evil" }]
            })
            .to_string(),
        );

        let loader = RuntimeExtensionLoader::new(dir.path().to_path_buf());
        let page = loader.list();

        let disabled = page
            .extensions
            .iter()
            .find(|item| item.id == "disabled-ext")
            .unwrap();
        assert_eq!(disabled.health_status, "healthy");
        assert!(!disabled.enabled);
        assert!(!disabled.has_view);
        assert!(loader.view_document("disabled-ext").is_none());

        let bad_slot = page
            .extensions
            .iter()
            .find(|item| item.id == "bad-slot")
            .unwrap();
        assert_eq!(bad_slot.health_status, "degraded");
        assert!(!bad_slot.has_view);
        assert!(loader.view_document("bad-slot").is_none());

        let bad_node = page
            .extensions
            .iter()
            .find(|item| item.id == "bad-node")
            .unwrap();
        assert_eq!(bad_node.health_status, "degraded");
        assert!(!bad_node.has_view);
        assert!(loader.view_document("bad-node").is_none());
    }
}
