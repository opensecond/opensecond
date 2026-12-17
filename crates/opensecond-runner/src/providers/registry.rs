//! Safe ACP Registry catalog client, atomic disk cache, and binary-first installer.
//!
//! Fetches and validates the ACP Registry manifest against `opensecond_core::providers::registry`,
//! caches it atomically under `<runner_home>/acp-registry/` with `If-None-Match` `ETag` support,
//! and installs/updates pinned agents strictly (requiring SHA-256 checksums for binaries and
//! explicit opt-in for unverified binaries or `--ignore-scripts` / `--only-binary` package
//! managers).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use jiff::Timestamp;
use opensecond_api::providers::registry::{
    AcpRegistryAgent, AcpRegistryPage, RegistryDistribution, RegistryIntegrity,
    RunnerRegistryInstall, RunnerRegistryUpdate, SandboxMode as ApiSandboxMode,
};
use opensecond_api::time::Timestamp as WireTime;
use opensecond_core::providers::registry::{
    DEFAULT_REGISTRY_URL, DEFAULT_SEARCH_LIMIT, MAX_AGENTS, MAX_REGISTRY_BYTES, RegistryAgent,
    RegistryManifest, RegistryPin, ResolvedDistribution, host_platform_targets, parse_registry,
    resolve_distribution, search_agents, valid_agent_id, valid_sha256_hex, valid_version,
};
use opensecond_core::providers::secrets::{build_minimal_env, env_refusal, env_value_ok};
use opensecond_core::providers::{
    Accent, DriverKind, EnvEntry, InstanceId, ProviderRecord, SandboxMode,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tar::{Archive, EntryType};
use url::{Host, Url};
use zip::ZipArchive;

use super::store::{ProviderStore, UpdateError};

/// Environment variable overriding the ACP Registry index URL (mostly for tests or mirrors).
pub const ENV_REGISTRY_URL: &str = "OPENSECOND_ACP_REGISTRY_URL";
/// In-memory and disk cache time-to-live (5 minutes).
pub const CACHE_TTL: Duration = Duration::from_mins(5);
/// HTTP request timeout for registry index fetches.
pub const INDEX_TIMEOUT: Duration = Duration::from_secs(30);
/// HTTP timeout for downloading a binary artifact.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(5);
/// Package manager install timeout.
pub const PKG_INSTALL_TIMEOUT: Duration = Duration::from_mins(5);
/// Hard cap on downloaded archive and total unpacked bytes (512 MiB).
pub const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
/// Hard cap on extracted file/directory entries per archive.
pub const MAX_ARCHIVE_FILES: usize = 4096;

static STAGING_SEQ: AtomicU64 = AtomicU64::new(1);

/// Errors returned by [`AcpRegistrySource`].
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    /// Invalid client input, policy refusal, or version mismatch (HTTP 400).
    #[error("{0}")]
    InvalidInput(String),
    /// Provider instance id already exists on this runner (HTTP 409).
    #[error("{0}")]
    Conflict(String),
    /// Provider instance id was not found on update (HTTP 404).
    #[error("{0}")]
    NotFound(String),
    /// Registry CDN / network / verification / extraction failure (HTTP 502).
    #[error("{0}")]
    Upstream(String),
    /// Local provider store persistence error (HTTP 500).
    #[error("{0}")]
    Store(String),
}

impl From<UpdateError> for RegistryError {
    fn from(err: UpdateError) -> Self {
        match err {
            UpdateError::Missing(msg) => {
                Self::NotFound(format!("no provider {msg} on this runner"))
            }
            UpdateError::Write(opensecond_core::providers::WriteError::Taken(id)) => {
                Self::Conflict(format!("there is already a provider {id} on this device"))
            }
            UpdateError::Patch(e) => Self::InvalidInput(e.to_string()),
            UpdateError::Write(e) => Self::InvalidInput(e.to_string()),
            UpdateError::File(e) => Self::Store(e.0),
            UpdateError::Secret(e) => Self::Store(e.to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheMeta {
    etag: Option<String>,
    cached_at: String,
    index_url: String,
}

#[derive(Debug, Clone)]
struct MemoryCache {
    index_url: String,
    manifest: RegistryManifest,
    etag: Option<String>,
    cached_at: Timestamp,
    fetched_at: Instant,
}

/// ACP Registry source, cache, and installer bound to one runner home directory.
#[derive(Debug, Clone)]
pub struct AcpRegistrySource {
    runner_home: PathBuf,
    index_url: String,
    http: reqwest::Client,
    memory: Arc<StdMutex<Option<MemoryCache>>>,
    fetch_lock: Arc<tokio::sync::Mutex<()>>,
    npm_command: PathBuf,
    uv_command: PathBuf,
    host_env_override: Option<Vec<(String, String)>>,
}

impl AcpRegistrySource {
    /// Creates a registry source rooted at `runner_home`, reading [`ENV_REGISTRY_URL`] if set
    /// or falling back to [`DEFAULT_REGISTRY_URL`].
    #[must_use]
    pub fn new(runner_home: PathBuf) -> Self {
        let index_url = std::env::var(ENV_REGISTRY_URL)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_REGISTRY_URL.to_owned());
        Self {
            runner_home,
            index_url,
            http: build_registry_http_client(),
            memory: Arc::default(),
            fetch_lock: Arc::default(),
            npm_command: PathBuf::from("npm"),
            uv_command: PathBuf::from("uv"),
            host_env_override: None,
        }
    }

    /// Overrides the registry index URL (for tests or private mirrors).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.index_url = url.into();
        self
    }

    /// Overrides the HTTP client (used by TLS mock tests).
    #[must_use]
    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http = client;
        self
    }

    /// Overrides the `npm` and `uv` binary paths (used by unit tests).
    #[must_use]
    pub fn with_package_tools(
        mut self,
        npm_command: impl Into<PathBuf>,
        uv_command: impl Into<PathBuf>,
    ) -> Self {
        self.npm_command = npm_command.into();
        self.uv_command = uv_command.into();
        self
    }

    /// Overrides the host environment passed into [`build_minimal_env`] (used by unit tests).
    #[must_use]
    pub fn with_host_env(mut self, env: Vec<(String, String)>) -> Self {
        self.host_env_override = Some(env);
        self
    }

    /// Directory where registry cache, staging, tools, and isolated homes live.
    #[must_use]
    pub fn registry_dir(&self) -> PathBuf {
        self.runner_home.join("acp-registry")
    }

    /// Dedicated isolated home directory for a registry-installed provider instance.
    #[must_use]
    pub fn isolated_home(&self, instance_id: &str) -> PathBuf {
        self.registry_dir().join("homes").join(instance_id)
    }

    /// Tools root for `(agent_id, version)`.
    #[must_use]
    pub fn tool_version_dir(&self, agent_id: &str, version: &str) -> PathBuf {
        self.registry_dir()
            .join("tools")
            .join(agent_id)
            .join(version)
    }

    fn cache_json_path(&self) -> PathBuf {
        self.registry_dir().join("registry.json")
    }

    fn cache_meta_path(&self) -> PathBuf {
        self.registry_dir().join("meta.json")
    }

    fn staging_parent(&self) -> PathBuf {
        self.registry_dir().join("staging")
    }

    /// Searches compatible registry agents, refreshing if requested or if cache expired.
    ///
    /// # Errors
    /// Returns [`RegistryError::InvalidInput`] if the configured URL is invalid, or
    /// [`RegistryError::Upstream`] if fetching fails with no valid disk cache fallback.
    pub async fn search(
        &self,
        query: &str,
        limit: usize,
        refresh: bool,
    ) -> Result<AcpRegistryPage, RegistryError> {
        let (manifest, cached_at, stale) = self.catalog(refresh).await?;
        let targets = host_platform_targets(std::env::consts::OS, std::env::consts::ARCH);
        let all_matches = search_agents(&manifest.agents, &targets, query, MAX_AGENTS);
        let total = all_matches.len();
        let cap = if limit == 0 {
            DEFAULT_SEARCH_LIMIT
        } else {
            limit.min(MAX_AGENTS)
        };
        let agents = all_matches
            .into_iter()
            .take(cap)
            .map(|(agent, dist)| to_api_agent(agent, &dist))
            .collect();
        let sandbox_available =
            crate::engine::sandbox::detect_available().map(|m| ApiSandboxMode::from(m.word()));
        Ok(AcpRegistryPage {
            agents,
            total,
            cached_at: Some(to_wire_time(cached_at)),
            stale,
            sandbox_available,
        })
    }

    /// Returns the latest version seen for `agent_id` from memory or disk cache without network I/O.
    #[must_use]
    pub fn latest_version(&self, agent_id: &str) -> Option<String> {
        if let Some(mem) = self
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|m| m.index_url == self.index_url)
        {
            return mem
                .manifest
                .agents
                .iter()
                .find(|a| a.id == agent_id)
                .map(|a| a.version.clone());
        }
        let disk = self.read_disk_cache().ok().flatten()?;
        let found = disk
            .0
            .agents
            .iter()
            .find(|a| a.id == agent_id)
            .map(|a| a.version.clone());
        *self.memory.lock().unwrap_or_else(PoisonError::into_inner) = Some(MemoryCache {
            index_url: self.index_url.clone(),
            manifest: disk.0,
            etag: disk.1.etag,
            cached_at: disk.2,
            fetched_at: Instant::now()
                .checked_sub(CACHE_TTL)
                .unwrap_or_else(Instant::now),
        });
        found
    }

    /// Installs a pinned ACP Registry agent and records it atomically in `store`.
    ///
    /// # Errors
    /// Returns [`RegistryError`] if input/policy validation fails, the id already exists, the
    /// manifest version differs from `req.version`, or download/verification/extraction fails.
    pub async fn install(
        &self,
        store: &ProviderStore,
        req: &RunnerRegistryInstall,
    ) -> Result<ProviderRecord, RegistryError> {
        let id = InstanceId::new(req.id.trim())
            .map_err(|e| RegistryError::InvalidInput(e.to_string()))?;
        let label = req.label.trim();
        if label.is_empty() || label.chars().count() > 60 {
            return Err(RegistryError::InvalidInput(
                "a label is 1 to 60 characters".to_owned(),
            ));
        }
        let accent = match req
            .accent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(hex) => {
                Some(Accent::new(hex).map_err(|e| RegistryError::InvalidInput(e.to_string()))?)
            }
            None => None,
        };
        if !valid_agent_id(&req.agent_id) {
            return Err(RegistryError::InvalidInput(format!(
                "invalid registry agent id {:?}",
                req.agent_id
            )));
        }
        if !valid_version(&req.version) {
            return Err(RegistryError::InvalidInput(format!(
                "invalid registry version {:?}",
                req.version
            )));
        }
        let sandbox = SandboxMode::parse(req.sandbox.as_str()).ok_or_else(|| {
            RegistryError::InvalidInput(format!("unknown sandbox mode {:?}", req.sandbox.as_str()))
        })?;
        if store
            .get(id.as_str())
            .map_err(|e| RegistryError::Store(e.0))?
            .is_some()
        {
            return Err(RegistryError::Conflict(format!(
                "there is already a provider {id} on this device"
            )));
        }

        let agent = self
            .resolve_pinned_agent(&req.agent_id, &req.version)
            .await?;
        let installed = self
            .prepare_and_install(
                &agent,
                sandbox,
                req.allow_unverified,
                req.allow_package_managers,
            )
            .await?;

        let mut record = ProviderRecord::new(id, DriverKind::Acp, label);
        record.accent = accent;
        record.command = Some(installed.command_path.display().to_string());
        record.args = installed.args;
        record.env = installed
            .env
            .into_iter()
            .map(|(name, value)| EnvEntry {
                name,
                value: Some(value),
                secret: None,
            })
            .collect();
        record.registry = Some(RegistryPin {
            agent_id: agent.id.clone(),
            version: agent.version.clone(),
            distribution: installed.distribution,
            sha256: installed.sha256,
            icon: agent.icon,
            sandbox,
            installed_at: Some(now_iso()),
        });
        let saved = store
            .install_registry_record(record)
            .map_err(RegistryError::from)?;
        self.prune_old_versions(store, &agent.id, &agent.version);
        Ok(saved)
    }

    /// Updates an existing registry-installed ACP provider instance to an exact pinned version.
    ///
    /// # Errors
    /// Returns [`RegistryError`] if the instance is missing, was not installed from the registry,
    /// the pinned version mismatches the fresh registry manifest, or installation fails.
    pub async fn update(
        &self,
        store: &ProviderStore,
        id: &str,
        req: &RunnerRegistryUpdate,
    ) -> Result<ProviderRecord, RegistryError> {
        if !valid_version(&req.version) {
            return Err(RegistryError::InvalidInput(format!(
                "invalid registry version {:?}",
                req.version
            )));
        }
        let existing = store
            .get(id)
            .map_err(|e| RegistryError::Store(e.0))?
            .ok_or_else(|| RegistryError::NotFound(format!("no provider {id} on this runner")))?;
        let old_pin = existing.registry.clone().ok_or_else(|| {
            RegistryError::InvalidInput(format!(
                "provider {id} was not installed from the ACP Registry"
            ))
        })?;
        let sandbox = match &req.sandbox {
            Some(s) => SandboxMode::parse(s.as_str()).ok_or_else(|| {
                RegistryError::InvalidInput(format!("unknown sandbox mode {:?}", s.as_str()))
            })?,
            None => old_pin.sandbox,
        };

        let agent = self
            .resolve_pinned_agent(&old_pin.agent_id, &req.version)
            .await?;
        let installed = self
            .prepare_and_install(
                &agent,
                sandbox,
                req.allow_unverified,
                req.allow_package_managers,
            )
            .await?;

        let saved = store
            .update_record(id, |record| {
                let mut next_env: Vec<EnvEntry> = Vec::new();
                // Keep any user-stored sensitive variables or custom env entries not replaced by
                // distribution defaults, while updating plain distribution variables cleanly.
                for existing_entry in &record.env {
                    if existing_entry.secret.is_some()
                        || !installed.env.contains_key(&existing_entry.name)
                    {
                        next_env.push(existing_entry.clone());
                    }
                }
                for (name, value) in installed.env {
                    if let Some(slot) = next_env.iter_mut().find(|e| e.name == name) {
                        if slot.secret.is_none() {
                            slot.value = Some(value);
                        }
                    } else {
                        next_env.push(EnvEntry {
                            name,
                            value: Some(value),
                            secret: None,
                        });
                    }
                }
                record.command = Some(installed.command_path.display().to_string());
                record.args = installed.args;
                record.env = next_env;
                record.registry = Some(RegistryPin {
                    agent_id: agent.id.clone(),
                    version: agent.version.clone(),
                    distribution: installed.distribution,
                    sha256: installed.sha256,
                    icon: agent.icon.clone(),
                    sandbox,
                    installed_at: Some(now_iso()),
                });
                Ok(())
            })
            .map_err(RegistryError::from)?;
        self.prune_old_versions(store, &agent.id, &agent.version);
        Ok(saved)
    }

    async fn resolve_pinned_agent(
        &self,
        agent_id: &str,
        expected_version: &str,
    ) -> Result<RegistryAgent, RegistryError> {
        let (manifest, _, stale) = self.catalog(true).await?;
        if stale {
            return Err(RegistryError::Upstream(
                "could not reach ACP Registry to verify pinned version".to_owned(),
            ));
        }
        let agent = manifest
            .agents
            .into_iter()
            .find(|a| a.id == agent_id)
            .ok_or_else(|| {
                RegistryError::InvalidInput(format!(
                    "agent {agent_id:?} was not found in the ACP Registry"
                ))
            })?;
        if agent.version != expected_version {
            return Err(RegistryError::InvalidInput(format!(
                "version mismatch for {agent_id}: requested {expected_version}, registry serves {}",
                agent.version
            )));
        }
        Ok(agent)
    }

    async fn prepare_and_install(
        &self,
        agent: &RegistryAgent,
        _sandbox: SandboxMode,
        allow_unverified: bool,
        allow_package_managers: bool,
    ) -> Result<InstalledArtifact, RegistryError> {
        let targets = host_platform_targets(std::env::consts::OS, std::env::consts::ARCH);
        let dist = resolve_distribution(agent, &targets).ok_or_else(|| {
            RegistryError::InvalidInput(format!(
                "agent {} has no compatible distribution for {}-{}",
                agent.id,
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?;

        for (k, v) in dist.env() {
            if let Some(refusal) = env_refusal(k) {
                return Err(RegistryError::InvalidInput(refusal.to_string()));
            }
            if !env_value_ok(v) {
                return Err(RegistryError::InvalidInput(format!(
                    "invalid env value for {k}"
                )));
            }
        }

        let installed = match dist {
            ResolvedDistribution::Binary {
                target,
                archive,
                cmd,
                sha256,
                args,
                env,
            } => {
                if sha256.is_none() && !allow_unverified {
                    return Err(RegistryError::InvalidInput(format!(
                        "binary distribution for {} lacks a SHA-256 checksum (allowUnverified required)",
                        agent.id
                    )));
                }
                self.install_binary(
                    &agent.id,
                    &agent.version,
                    &target,
                    &archive,
                    &cmd,
                    sha256.as_deref(),
                    args,
                    env,
                )
                .await?
            }
            ResolvedDistribution::Npx { package, args, env } => {
                if !allow_package_managers {
                    return Err(RegistryError::InvalidInput(format!(
                        "npx package distribution for {} requires allowPackageManagers",
                        agent.id
                    )));
                }
                self.install_npx(&agent.id, &agent.version, &package, args, env)
                    .await?
            }
            ResolvedDistribution::Uvx { package, args, env } => {
                if !allow_package_managers {
                    return Err(RegistryError::InvalidInput(format!(
                        "uvx package distribution for {} requires allowPackageManagers",
                        agent.id
                    )));
                }
                self.install_uvx(&agent.id, &agent.version, &package, args, env)
                    .await?
            }
        };

        Ok(installed)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "keeps binary download, checksum, staging, and final atomic placement cohesive"
    )]
    async fn install_binary(
        &self,
        agent_id: &str,
        version: &str,
        target: &str,
        archive_url: &str,
        cmd: &str,
        expected_sha256: Option<&str>,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    ) -> Result<InstalledArtifact, RegistryError> {
        let parsed_url = validate_url(archive_url)?;
        let kind = classify_archive_url(&parsed_url)?;
        let rel_cmd = validate_rel_cmd(cmd)?;

        ensure_private_dir(&self.staging_parent()).map_err(|e| {
            RegistryError::Upstream(format!("cannot create registry staging dir: {e}"))
        })?;
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let stage_dir = self
            .staging_parent()
            .join(format!("{agent_id}-{version}-{}-{seq}", std::process::id()));
        ensure_private_dir(&stage_dir)
            .map_err(|e| RegistryError::Upstream(format!("cannot create staging dir: {e}")))?;
        let download_file = self.staging_parent().join(format!(
            ".dl-{agent_id}-{version}-{}-{seq}",
            std::process::id()
        ));
        let _guard = StagingCleanup {
            stage_dir: stage_dir.clone(),
            extra_file: Some(download_file.clone()),
        };

        let verified_sha256 = self
            .download_and_verify(&parsed_url, &download_file, expected_sha256)
            .await?;

        match kind {
            ArchiveKind::TarGz => extract_tar_gz(&download_file, &stage_dir)?,
            ArchiveKind::Zip => extract_zip(&download_file, &stage_dir)?,
            ArchiveKind::Raw => place_raw_executable(&download_file, &stage_dir, &rel_cmd)?,
        }

        let staged_cmd = resolve_cmd_inside_staging(&stage_dir, &rel_cmd)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&staged_cmd, fs::Permissions::from_mode(0o755)).map_err(|e| {
                RegistryError::Upstream(format!(
                    "cannot mark {} executable: {e}",
                    staged_cmd.display()
                ))
            })?;
        }
        let canon_stage = fs::canonicalize(&stage_dir)
            .map_err(|e| RegistryError::Upstream(format!("cannot canonicalize staging: {e}")))?;
        let rel_inside_stage = staged_cmd
            .strip_prefix(&canon_stage)
            .map_err(|_| {
                RegistryError::Upstream("resolved command escaped staging root".to_owned())
            })?
            .to_path_buf();

        let final_dir = self.tool_version_dir(agent_id, version).join(target);
        atomic_place_dir(&stage_dir, &final_dir)?;

        Ok(InstalledArtifact {
            command_path: final_dir.join(rel_inside_stage),
            distribution: opensecond_core::providers::RegistryDistributionKind::Binary,
            sha256: expected_sha256.map(|_| verified_sha256),
            args,
            env,
        })
    }

    async fn download_and_verify(
        &self,
        url: &Url,
        dest: &Path,
        expected_sha256: Option<&str>,
    ) -> Result<String, RegistryError> {
        let mut resp = tokio::time::timeout(DOWNLOAD_TIMEOUT, self.http.get(url.as_str()).send())
            .await
            .map_err(|_| RegistryError::Upstream(format!("timed out downloading {url}")))?
            .map_err(|e| RegistryError::Upstream(format!("failed to download {url}: {e}")))?;

        if !resp.status().is_success() {
            return Err(RegistryError::Upstream(format!(
                "artifact server returned {} for {url}",
                resp.status()
            )));
        }
        if let Some(len) = resp.content_length()
            && len > MAX_ARCHIVE_BYTES
        {
            return Err(RegistryError::Upstream(format!(
                "artifact {url} size ({len} bytes) exceeds 512 MiB limit"
            )));
        }

        let mut file = create_private_file(dest)
            .map_err(|e| RegistryError::Upstream(format!("cannot create download file: {e}")))?;
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let stream_res = tokio::time::timeout(DOWNLOAD_TIMEOUT, async {
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| RegistryError::Upstream(format!("download stream error: {e}")))?
            {
                let next_total = total
                    .checked_add(chunk.len() as u64)
                    .ok_or_else(|| RegistryError::Upstream("artifact size overflow".to_owned()))?;
                if next_total > MAX_ARCHIVE_BYTES {
                    return Err(RegistryError::Upstream(
                        "artifact exceeded 512 MiB cap while downloading".to_owned(),
                    ));
                }
                total = next_total;
                hasher.update(&chunk);
                file.write_all(&chunk).map_err(|e| {
                    RegistryError::Upstream(format!("cannot write downloaded chunk: {e}"))
                })?;
            }
            file.flush()
                .map_err(|e| RegistryError::Upstream(format!("cannot flush download file: {e}")))?;
            Ok::<_, RegistryError>(())
        })
        .await
        .map_err(|_| RegistryError::Upstream(format!("timed out streaming {url}")))?;
        stream_res?;

        let actual_hex = digest_hex(&hasher.finalize());
        if let Some(expected) = expected_sha256 {
            let norm = valid_sha256_hex(expected).ok_or_else(|| {
                RegistryError::InvalidInput("expected SHA-256 is invalid".to_owned())
            })?;
            if actual_hex != norm {
                return Err(RegistryError::Upstream(format!(
                    "SHA-256 mismatch for {url}: expected {norm}, got {actual_hex}"
                )));
            }
        }
        Ok(actual_hex)
    }

    async fn install_npx(
        &self,
        agent_id: &str,
        version: &str,
        package: &str,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    ) -> Result<InstalledArtifact, RegistryError> {
        ensure_private_dir(&self.staging_parent()).map_err(|e| {
            RegistryError::Upstream(format!("cannot create registry staging dir: {e}"))
        })?;
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let stage_dir = self.staging_parent().join(format!(
            "{agent_id}-{version}-npx-{}-{seq}",
            std::process::id()
        ));
        let npm_prefix = stage_dir.join("npm");
        ensure_private_dir(&npm_prefix)
            .map_err(|e| RegistryError::Upstream(format!("cannot create npm staging dir: {e}")))?;
        let _guard = StagingCleanup {
            stage_dir: stage_dir.clone(),
            extra_file: None,
        };

        let host_env = self.host_env();
        let minimal_env = build_minimal_env(&host_env, &[], &[], &[]);

        let npm_args = vec![
            "install".to_owned(),
            "--global".to_owned(),
            "--ignore-scripts".to_owned(),
            "--no-audit".to_owned(),
            "--no-fund".to_owned(),
            "--prefix".to_owned(),
            npm_prefix.display().to_string(),
            package.to_owned(),
        ];

        run_pkg_command(&self.npm_command, &npm_args, &minimal_env).await?;

        let staged_exe = find_npm_executable(&npm_prefix, package)?;
        let canon_prefix = fs::canonicalize(&npm_prefix)
            .map_err(|e| RegistryError::Upstream(format!("cannot canonicalize npm prefix: {e}")))?;
        let canon_exe = fs::canonicalize(&staged_exe).map_err(|e| {
            RegistryError::Upstream(format!(
                "installed npm executable {} cannot be resolved: {e}",
                staged_exe.display()
            ))
        })?;
        if !canon_exe.starts_with(&canon_prefix) {
            return Err(RegistryError::Upstream(format!(
                "refusing npm executable {} that escaped prefix {}",
                canon_exe.display(),
                canon_prefix.display()
            )));
        }
        let rel_exe = staged_exe
            .strip_prefix(&stage_dir)
            .map_err(|_| {
                RegistryError::Upstream("npm executable was outside staging directory".to_owned())
            })?
            .to_path_buf();

        let final_dir = self.tool_version_dir(agent_id, version).join("npx");
        atomic_place_dir(&stage_dir, &final_dir)?;

        let final_prefix = final_dir.join("npm");
        let final_exe = final_dir.join(rel_exe);
        let canon_final_prefix = fs::canonicalize(&final_prefix).map_err(|e| {
            RegistryError::Upstream(format!("cannot canonicalize final npm prefix: {e}"))
        })?;
        let canon_final_exe = fs::canonicalize(&final_exe).map_err(|e| {
            RegistryError::Upstream(format!("cannot canonicalize final npm executable: {e}"))
        })?;
        if !canon_final_exe.starts_with(&canon_final_prefix) {
            return Err(RegistryError::Upstream(
                "installed npm shim resolved outside install prefix".to_owned(),
            ));
        }

        Ok(InstalledArtifact {
            command_path: final_exe,
            distribution: opensecond_core::providers::RegistryDistributionKind::Npx,
            sha256: None,
            args,
            env,
        })
    }

    async fn install_uvx(
        &self,
        agent_id: &str,
        version: &str,
        package: &str,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    ) -> Result<InstalledArtifact, RegistryError> {
        ensure_private_dir(&self.staging_parent()).map_err(|e| {
            RegistryError::Upstream(format!("cannot create registry staging dir: {e}"))
        })?;
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let stage_dir = self.staging_parent().join(format!(
            "{agent_id}-{version}-uvx-{}-{seq}",
            std::process::id()
        ));
        let uv_tools = stage_dir.join("uv").join("tools");
        let uv_bin = stage_dir.join("uv").join("bin");
        ensure_private_dir(&uv_tools)
            .map_err(|e| RegistryError::Upstream(format!("cannot create uv tools dir: {e}")))?;
        ensure_private_dir(&uv_bin)
            .map_err(|e| RegistryError::Upstream(format!("cannot create uv bin dir: {e}")))?;
        let _guard = StagingCleanup {
            stage_dir: stage_dir.clone(),
            extra_file: None,
        };

        let host_env = self.host_env();
        let runner_env = vec![
            ("UV_TOOL_DIR".to_owned(), uv_tools.display().to_string()),
            ("UV_TOOL_BIN_DIR".to_owned(), uv_bin.display().to_string()),
            ("UV_NO_PROGRESS".to_owned(), "1".to_owned()),
        ];
        let minimal_env = build_minimal_env(&host_env, &[], &[], &runner_env);

        let uv_args = vec![
            "tool".to_owned(),
            "install".to_owned(),
            "--only-binary".to_owned(),
            ":all:".to_owned(),
            "--isolated".to_owned(),
            "--force".to_owned(),
            package.to_owned(),
        ];
        run_pkg_command(&self.uv_command, &uv_args, &minimal_env).await?;

        let bin_dir_out = run_pkg_command(
            &self.uv_command,
            &["tool".to_owned(), "dir".to_owned(), "--bin".to_owned()],
            &minimal_env,
        )
        .await?;
        let reported_bin = PathBuf::from(bin_dir_out.trim());
        if !reported_bin.is_dir() {
            return Err(RegistryError::Upstream(format!(
                "uv tool dir --bin returned missing directory {}",
                reported_bin.display()
            )));
        }

        let pkg_name = package.split("==").next().unwrap_or(package).trim();
        let staged_exe = find_bin_entry(&reported_bin, &[pkg_name, &pkg_name.replace('-', "_")])?
            .ok_or_else(|| {
            RegistryError::Upstream(format!(
                "no executable for {pkg_name} found in {}",
                reported_bin.display()
            ))
        })?;

        let final_dir = self.tool_version_dir(agent_id, version).join("uvx");
        let final_exe = if let Ok(rel) = staged_exe.strip_prefix(&stage_dir) {
            let rel = rel.to_path_buf();
            atomic_place_dir(&stage_dir, &final_dir)?;
            final_dir.join(rel)
        } else {
            atomic_place_dir(&stage_dir, &final_dir)?;
            staged_exe
        };

        Ok(InstalledArtifact {
            command_path: final_exe,
            distribution: opensecond_core::providers::RegistryDistributionKind::Uvx,
            sha256: None,
            args,
            env,
        })
    }

    fn host_env(&self) -> Vec<(String, String)> {
        self.host_env_override
            .clone()
            .unwrap_or_else(|| std::env::vars().collect())
    }

    fn prune_old_versions(&self, store: &ProviderStore, agent_id: &str, current_version: &str) {
        let agent_tools_dir = self.registry_dir().join("tools").join(agent_id);
        let Ok(entries) = fs::read_dir(&agent_tools_dir) else {
            return;
        };
        let pinned_elsewhere: Vec<String> = store
            .read()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| r.registry)
            .filter(|pin| pin.agent_id == agent_id && pin.version != current_version)
            .map(|pin| pin.version)
            .collect();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let ver = name.to_string_lossy();
            if ver == current_version || pinned_elsewhere.iter().any(|p| p == ver.as_ref()) {
                continue;
            }
            let path = entry.path();
            let res = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if let Err(e) = res {
                tracing::warn!(
                    path = %path.display(),
                    "failed to prune old ACP registry tool version: {e}"
                );
            }
        }
    }

    async fn catalog(
        &self,
        refresh: bool,
    ) -> Result<(RegistryManifest, Timestamp, bool), RegistryError> {
        let _validated = validate_url(&self.index_url)?;

        if !refresh
            && let Some(mem) = self
                .memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .filter(|m| m.index_url == self.index_url && m.fetched_at.elapsed() < CACHE_TTL)
        {
            return Ok((mem.manifest.clone(), mem.cached_at, false));
        }

        let _flight = self.fetch_lock.lock().await;

        if !refresh
            && let Some(mem) = self
                .memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .filter(|m| m.index_url == self.index_url && m.fetched_at.elapsed() < CACHE_TTL)
        {
            return Ok((mem.manifest.clone(), mem.cached_at, false));
        }

        let disk_cache = self.read_disk_cache().ok().flatten();
        if !refresh
            && let Some((manifest, meta, cached_at)) = &disk_cache
            && meta.index_url == self.index_url
            && let Ok(age) = Timestamp::now().duration_since(*cached_at).try_into()
            && age < CACHE_TTL
        {
            let age_std: Duration = age;
            *self.memory.lock().unwrap_or_else(PoisonError::into_inner) = Some(MemoryCache {
                index_url: self.index_url.clone(),
                manifest: manifest.clone(),
                etag: meta.etag.clone(),
                cached_at: *cached_at,
                fetched_at: Instant::now()
                    .checked_sub(age_std)
                    .unwrap_or_else(Instant::now),
            });
            return Ok((manifest.clone(), *cached_at, false));
        }

        let known_etag = self.known_etag(disk_cache.as_ref());
        self.fetch_and_update_catalog(disk_cache, known_etag.as_deref())
            .await
    }

    fn known_etag(
        &self,
        disk_cache: Option<&(RegistryManifest, CacheMeta, Timestamp)>,
    ) -> Option<String> {
        self.memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|m| m.index_url == self.index_url)
            .and_then(|m| m.etag.clone())
            .or_else(|| {
                disk_cache
                    .filter(|(_, meta, _)| meta.index_url == self.index_url)
                    .and_then(|(_, meta, _)| meta.etag.clone())
            })
    }

    async fn fetch_and_update_catalog(
        &self,
        disk_cache: Option<(RegistryManifest, CacheMeta, Timestamp)>,
        known_etag: Option<&str>,
    ) -> Result<(RegistryManifest, Timestamp, bool), RegistryError> {
        let mut req = self.http.get(&self.index_url).timeout(INDEX_TIMEOUT);
        if let Some(etag) = known_etag {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag);
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                if let Some((manifest, _, cached_at)) = disk_cache {
                    tracing::warn!(
                        url = %self.index_url,
                        "ACP registry fetch failed ({e}); serving stale disk cache"
                    );
                    return Ok((manifest, cached_at, true));
                }
                return Err(RegistryError::Upstream(format!(
                    "failed to fetch ACP registry {}: {e}",
                    self.index_url
                )));
            }
        };

        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return self.handle_not_modified(disk_cache, &resp);
        }

        if !resp.status().is_success() {
            let status = resp.status();
            if status.is_server_error()
                && let Some((manifest, _, cached_at)) = disk_cache
            {
                tracing::warn!(
                    url = %self.index_url,
                    %status,
                    "ACP registry returned server error; serving stale disk cache"
                );
                return Ok((manifest, cached_at, true));
            }
            return Err(RegistryError::Upstream(format!(
                "ACP registry {} returned HTTP {status}",
                self.index_url
            )));
        }

        if let Some(len) = resp.content_length()
            && len > MAX_REGISTRY_BYTES as u64
        {
            return Err(RegistryError::Upstream(format!(
                "ACP registry manifest size ({len} bytes) exceeded {MAX_REGISTRY_BYTES} bytes"
            )));
        }

        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 512)
            .map(str::to_owned);

        let bytes = read_capped_body(resp, MAX_REGISTRY_BYTES).await?;
        let (manifest, warnings) =
            parse_registry(&bytes).map_err(|e| RegistryError::Upstream(e.to_string()))?;
        for w in warnings {
            tracing::debug!("{w}");
        }

        let now_ts = Timestamp::now();
        let meta = CacheMeta {
            etag: etag.clone(),
            cached_at: format_ts(now_ts),
            index_url: self.index_url.clone(),
        };
        if let Err(e) = self.write_disk_cache(&bytes, &meta) {
            tracing::warn!("failed to persist ACP registry disk cache: {e}");
        }

        *self.memory.lock().unwrap_or_else(PoisonError::into_inner) = Some(MemoryCache {
            index_url: self.index_url.clone(),
            manifest: manifest.clone(),
            etag,
            cached_at: now_ts,
            fetched_at: Instant::now(),
        });

        Ok((manifest, now_ts, false))
    }

    fn handle_not_modified(
        &self,
        disk_cache: Option<(RegistryManifest, CacheMeta, Timestamp)>,
        resp: &reqwest::Response,
    ) -> Result<(RegistryManifest, Timestamp, bool), RegistryError> {
        let Some((manifest, mut meta, _)) = disk_cache else {
            return Err(RegistryError::Upstream(
                "ACP registry returned 304 Not Modified without a cached manifest".to_owned(),
            ));
        };
        let now_ts = Timestamp::now();
        if let Some(new_etag) = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 512)
        {
            meta.etag = Some(new_etag.to_owned());
        }
        meta.cached_at = format_ts(now_ts);
        meta.index_url.clone_from(&self.index_url);
        self.write_disk_meta(&meta);
        *self.memory.lock().unwrap_or_else(PoisonError::into_inner) = Some(MemoryCache {
            index_url: self.index_url.clone(),
            manifest: manifest.clone(),
            etag: meta.etag,
            cached_at: now_ts,
            fetched_at: Instant::now(),
        });
        Ok((manifest, now_ts, false))
    }

    fn read_disk_cache(&self) -> io::Result<Option<(RegistryManifest, CacheMeta, Timestamp)>> {
        let json_path = self.cache_json_path();
        let meta_path = self.cache_meta_path();
        if !json_path.is_file() || !meta_path.is_file() {
            return Ok(None);
        }
        let bytes = fs::read(&json_path)?;
        if bytes.len() > MAX_REGISTRY_BYTES {
            return Ok(None);
        }
        let meta_bytes = fs::read(&meta_path)?;
        let Ok(meta) = serde_json::from_slice::<CacheMeta>(&meta_bytes) else {
            return Ok(None);
        };
        let Ok(cached_at) = meta.cached_at.parse::<Timestamp>() else {
            return Ok(None);
        };
        let Ok((manifest, _)) = parse_registry(&bytes) else {
            return Ok(None);
        };
        Ok(Some((manifest, meta, cached_at)))
    }

    fn write_disk_cache(&self, bytes: &[u8], meta: &CacheMeta) -> io::Result<()> {
        ensure_private_dir(&self.registry_dir())?;
        atomic_write_private(&self.cache_json_path(), bytes)?;
        let meta_json = serde_json::to_vec_pretty(meta).map_err(io::Error::other)?;
        atomic_write_private(&self.cache_meta_path(), &meta_json)
    }

    fn write_disk_meta(&self, meta: &CacheMeta) {
        if let Ok(meta_json) = serde_json::to_vec_pretty(meta)
            && let Err(e) = atomic_write_private(&self.cache_meta_path(), &meta_json)
        {
            tracing::warn!("failed to update ACP registry cache metadata: {e}");
        }
    }
}

struct InstalledArtifact {
    command_path: PathBuf,
    distribution: opensecond_core::providers::RegistryDistributionKind,
    sha256: Option<String>,
    args: Vec<String>,
    env: BTreeMap<String, String>,
}

struct StagingCleanup {
    stage_dir: PathBuf,
    extra_file: Option<PathBuf>,
}

impl Drop for StagingCleanup {
    fn drop(&mut self) {
        if self.stage_dir.exists() {
            drop(fs::remove_dir_all(&self.stage_dir));
        }
        if let Some(f) = &self.extra_file
            && f.exists()
        {
            drop(fs::remove_file(f));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveKind {
    TarGz,
    Zip,
    Raw,
}

fn classify_archive_url(url: &Url) -> Result<ArchiveKind, RegistryError> {
    let lower = url.path().to_ascii_lowercase();
    let ext = Path::new(&lower).extension().and_then(|e| e.to_str());
    if lower.ends_with(".tar.gz") || ext.is_some_and(|e| e.eq_ignore_ascii_case("tgz")) {
        Ok(ArchiveKind::TarGz)
    } else if ext.is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        Ok(ArchiveKind::Zip)
    } else if [".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".7z", ".rar"]
        .iter()
        .any(|bad| lower.ends_with(bad))
    {
        Err(RegistryError::Upstream(format!(
            "unsupported archive format for {url}"
        )))
    } else {
        Ok(ArchiveKind::Raw)
    }
}

/// Validates that `raw` is a clean HTTPS URL, or loopback HTTP URL (`127.0.0.1`, `localhost`,
/// `[::1]`) for test mocks, with no embedded credentials.
///
/// # Errors
/// Returns [`RegistryError::InvalidInput`] if the URL fails scheme, host, or credential rules.
pub fn validate_url(raw: &str) -> Result<Url, RegistryError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(RegistryError::InvalidInput(
            "invalid ACP registry URL".to_owned(),
        ));
    }
    let url = Url::parse(trimmed)
        .map_err(|e| RegistryError::InvalidInput(format!("invalid ACP registry URL: {e}")))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(RegistryError::InvalidInput(
            "ACP registry URLs must not contain embedded credentials".to_owned(),
        ));
    }
    match url.scheme() {
        "https" => {
            if url.host().is_none() {
                return Err(RegistryError::InvalidInput(
                    "ACP registry HTTPS URL must have a host".to_owned(),
                ));
            }
            Ok(url)
        }
        "http" if is_loopback_host(url.host().as_ref()) => Ok(url),
        "http" => Err(RegistryError::InvalidInput(
            "ACP registry URL must use HTTPS (plain HTTP allowed only for loopback test mocks)"
                .to_owned(),
        )),
        other => Err(RegistryError::InvalidInput(format!(
            "unsupported ACP registry URL scheme {other:?}"
        ))),
    }
}

fn is_loopback_host(host: Option<&Host<&str>>) -> bool {
    match host {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => *ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => *ip == Ipv6Addr::LOCALHOST,
        None => false,
    }
}

fn build_registry_http_client() -> reqwest::Client {
    let tls = crate::client::tls().unwrap_or_else(|_| {
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap_or_else(|_| unreachable_fallback_tls())
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth()
    });
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        if validate_url(attempt.url().as_str()).is_err() {
            return attempt.error("redirect target refused by URL security policy");
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(policy)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

#[expect(
    clippy::expect_used,
    reason = "only reachable if rustls default cipher suites fail to initialize"
)]
fn unreachable_fallback_tls() -> rustls::ConfigBuilder<rustls::ClientConfig, rustls::WantsVerifier>
{
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default rustls protocol versions")
}

async fn read_capped_body(resp: reqwest::Response, cap: usize) -> Result<Vec<u8>, RegistryError> {
    let mut resp = resp;
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| RegistryError::Upstream(format!("failed reading ACP registry body: {e}")))?
    {
        let Some(next_len) = buf.len().checked_add(chunk.len()) else {
            return Err(RegistryError::Upstream(
                "ACP registry manifest overflow".to_owned(),
            ));
        };
        if next_len > cap {
            return Err(RegistryError::Upstream(format!(
                "ACP registry manifest exceeded {cap} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn validate_rel_cmd(cmd: &str) -> Result<PathBuf, RegistryError> {
    if cmd.trim().is_empty() {
        return Err(RegistryError::Upstream(
            "registry command path is empty".to_owned(),
        ));
    }
    let rel = validate_archive_entry_path(cmd.trim())?;
    if rel.as_os_str().is_empty() {
        return Err(RegistryError::Upstream(format!(
            "registry command {cmd:?} resolves to empty path"
        )));
    }
    Ok(rel)
}

fn validate_archive_entry_path(raw: &str) -> Result<PathBuf, RegistryError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(RegistryError::Upstream(format!(
            "archive entry {raw:?} is empty or contains NUL byte"
        )));
    }
    if raw.starts_with('/') || raw.starts_with('\\') || raw.contains('\\') {
        return Err(RegistryError::Upstream(format!(
            "archive entry {raw:?} uses absolute or backslash path"
        )));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(RegistryError::Upstream(format!(
            "archive entry {raw:?} contains a drive prefix"
        )));
    }
    if raw.contains(':') {
        return Err(RegistryError::Upstream(format!(
            "archive entry {raw:?} contains ':'"
        )));
    }

    let mut clean = PathBuf::new();
    for component in Path::new(raw).components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(RegistryError::Upstream(format!(
                    "archive entry {raw:?} escapes extraction root"
                )));
            }
        }
    }
    Ok(clean)
}

fn extract_tar_gz(archive_path: &Path, stage_dir: &Path) -> Result<(), RegistryError> {
    // Pass 1: inspect every archive entry before writing anything to disk.
    let file = File::open(archive_path)
        .map_err(|e| RegistryError::Upstream(format!("cannot open downloaded archive: {e}")))?;
    let mut inspect = Archive::new(GzDecoder::new(file));
    let mut count: usize = 0;
    let mut total_unpacked: u64 = 0;
    for entry_res in inspect
        .entries()
        .map_err(|e| RegistryError::Upstream(format!("invalid tar.gz archive: {e}")))?
    {
        let entry =
            entry_res.map_err(|e| RegistryError::Upstream(format!("corrupt tar.gz entry: {e}")))?;
        count += 1;
        if count > MAX_ARCHIVE_FILES {
            return Err(RegistryError::Upstream(format!(
                "tar.gz archive exceeds {MAX_ARCHIVE_FILES} entries"
            )));
        }
        let etype = entry.header().entry_type();
        if !matches!(etype, EntryType::Regular | EntryType::Directory) {
            return Err(RegistryError::Upstream(format!(
                "refusing unsupported tar entry type {etype:?}"
            )));
        }
        if entry
            .link_name()
            .map_err(|e| RegistryError::Upstream(format!("invalid tar link header: {e}")))?
            .is_some()
        {
            return Err(RegistryError::Upstream(
                "refusing tar entry carrying link target".to_owned(),
            ));
        }
        let raw_bytes = entry.path_bytes();
        if raw_bytes.contains(&0) {
            return Err(RegistryError::Upstream(
                "refusing tar entry containing NUL byte".to_owned(),
            ));
        }
        let raw_path = std::str::from_utf8(&raw_bytes).map_err(|_| {
            RegistryError::Upstream("refusing tar entry with non-UTF-8 path".to_owned())
        })?;
        let clean = validate_archive_entry_path(raw_path)?;
        if etype == EntryType::Regular && clean.as_os_str().is_empty() {
            return Err(RegistryError::Upstream(format!(
                "refusing regular tar entry with empty path {raw_path:?}"
            )));
        }
        let size = entry.size();
        total_unpacked = total_unpacked
            .checked_add(size)
            .filter(|&s| s <= MAX_ARCHIVE_BYTES)
            .ok_or_else(|| {
                RegistryError::Upstream("tar.gz unpacked size exceeds 512 MiB limit".to_owned())
            })?;
    }

    // Pass 2: extract inspected entries enforcing remaining uncompressed byte budget.
    let file = File::open(archive_path)
        .map_err(|e| RegistryError::Upstream(format!("cannot reopen archive: {e}")))?;
    let mut extract = Archive::new(GzDecoder::new(file));
    let mut remaining = MAX_ARCHIVE_BYTES;
    for entry_res in extract
        .entries()
        .map_err(|e| RegistryError::Upstream(format!("invalid tar.gz archive: {e}")))?
    {
        let mut entry =
            entry_res.map_err(|e| RegistryError::Upstream(format!("corrupt tar.gz entry: {e}")))?;
        let etype = entry.header().entry_type();
        let raw_bytes = entry.path_bytes();
        let raw_path_owned = std::str::from_utf8(&raw_bytes)
            .map_err(|_| {
                RegistryError::Upstream("refusing tar entry with non-UTF-8 path".to_owned())
            })?
            .to_owned();
        drop(raw_bytes);
        let rel = validate_archive_entry_path(&raw_path_owned)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dst = stage_dir.join(&rel);
        if etype == EntryType::Directory {
            ensure_safe_dir(stage_dir, &dst)?;
            continue;
        }
        if let Some(parent) = dst.parent() {
            ensure_safe_dir(stage_dir, parent)?;
        }
        let mode = entry.header().mode().ok();
        let mut out = create_staged_file(&dst, mode)?;
        let written = io::copy(&mut (&mut entry).take(remaining + 1), &mut out).map_err(|e| {
            RegistryError::Upstream(format!("failed extracting {raw_path_owned:?}: {e}"))
        })?;
        if written > remaining {
            return Err(RegistryError::Upstream(
                "tar.gz decompressed stream exceeded 512 MiB limit".to_owned(),
            ));
        }
        remaining -= written;
        out.flush()
            .map_err(|e| RegistryError::Upstream(format!("failed flushing extracted file: {e}")))?;
    }
    Ok(())
}

fn extract_zip(archive_path: &Path, stage_dir: &Path) -> Result<(), RegistryError> {
    let file = File::open(archive_path)
        .map_err(|e| RegistryError::Upstream(format!("cannot open zip archive: {e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| RegistryError::Upstream(format!("invalid zip archive: {e}")))?;
    if archive.len() > MAX_ARCHIVE_FILES {
        return Err(RegistryError::Upstream(format!(
            "zip archive exceeds {MAX_ARCHIVE_FILES} entries"
        )));
    }

    // Pass 1: inspect all zip entries before extracting anything.
    let mut total_unpacked: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| RegistryError::Upstream(format!("invalid zip entry #{i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| RegistryError::Upstream(format!("invalid zip entry name: {e}")))?
            .into_owned();
        if entry.enclosed_name().is_none() {
            return Err(RegistryError::Upstream(format!(
                "zip entry {name:?} escapes extraction root"
            )));
        }
        let clean = validate_archive_entry_path(&name)?;
        if entry.is_symlink() {
            return Err(RegistryError::Upstream(format!(
                "refusing symlink zip entry {name:?}"
            )));
        }
        if entry.encrypted() {
            return Err(RegistryError::Upstream(format!(
                "refusing encrypted zip entry {name:?}"
            )));
        }
        if let Some(mode) = entry.unix_mode() {
            let kind = mode & 0o170_000;
            if kind != 0 && kind != 0o100_000 && kind != 0o040_000 {
                return Err(RegistryError::Upstream(format!(
                    "refusing special zip entry {name:?}"
                )));
            }
        }
        if !entry.is_dir() && clean.as_os_str().is_empty() {
            return Err(RegistryError::Upstream(format!(
                "refusing zip entry with empty path {name:?}"
            )));
        }
        total_unpacked = total_unpacked
            .checked_add(entry.size())
            .filter(|&s| s <= MAX_ARCHIVE_BYTES)
            .ok_or_else(|| {
                RegistryError::Upstream("zip unpacked size exceeds 512 MiB limit".to_owned())
            })?;
    }

    // Pass 2: extract into stage_dir with hard byte cap.
    let mut remaining = MAX_ARCHIVE_BYTES;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| RegistryError::Upstream(format!("invalid zip entry #{i}: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| RegistryError::Upstream(format!("invalid zip entry name: {e}")))?
            .into_owned();
        let rel = validate_archive_entry_path(&name)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dst = stage_dir.join(&rel);
        if entry.is_dir() {
            ensure_safe_dir(stage_dir, &dst)?;
            continue;
        }
        if let Some(parent) = dst.parent() {
            ensure_safe_dir(stage_dir, parent)?;
        }
        let mode = entry.unix_mode();
        let mut out = create_staged_file(&dst, mode)?;
        let written = io::copy(&mut (&mut entry).take(remaining + 1), &mut out)
            .map_err(|e| RegistryError::Upstream(format!("failed extracting {name:?}: {e}")))?;
        if written > remaining {
            return Err(RegistryError::Upstream(
                "zip decompressed stream exceeded 512 MiB limit".to_owned(),
            ));
        }
        remaining -= written;
        out.flush()
            .map_err(|e| RegistryError::Upstream(format!("failed flushing extracted file: {e}")))?;
    }
    Ok(())
}

fn place_raw_executable(
    downloaded: &Path,
    stage_dir: &Path,
    rel_cmd: &Path,
) -> Result<(), RegistryError> {
    let dst = stage_dir.join(rel_cmd);
    if let Some(parent) = dst.parent() {
        ensure_safe_dir(stage_dir, parent)?;
    }
    let mut src = File::open(downloaded)
        .map_err(|e| RegistryError::Upstream(format!("cannot open downloaded binary: {e}")))?;
    let mut out = create_staged_file(&dst, Some(0o755))?;
    io::copy(&mut src, &mut out)
        .map_err(|e| RegistryError::Upstream(format!("cannot copy downloaded binary: {e}")))?;
    out.flush()
        .map_err(|e| RegistryError::Upstream(format!("cannot flush binary: {e}")))?;
    Ok(())
}

fn resolve_cmd_inside_staging(stage_dir: &Path, rel_cmd: &Path) -> Result<PathBuf, RegistryError> {
    let staged_cmd = stage_dir.join(rel_cmd);
    let meta = fs::symlink_metadata(&staged_cmd).map_err(|e| {
        RegistryError::Upstream(format!(
            "installed command {} missing after extraction: {e}",
            rel_cmd.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(RegistryError::Upstream(format!(
            "installed command {} is not a regular file",
            rel_cmd.display()
        )));
    }
    let canon_root = fs::canonicalize(stage_dir)
        .map_err(|e| RegistryError::Upstream(format!("cannot canonicalize staging root: {e}")))?;
    let canon_cmd = fs::canonicalize(&staged_cmd).map_err(|e| {
        RegistryError::Upstream(format!("cannot canonicalize installed command: {e}"))
    })?;
    if !canon_cmd.starts_with(&canon_root) || canon_cmd == canon_root {
        return Err(RegistryError::Upstream(format!(
            "installed command {} escaped staging directory",
            rel_cmd.display()
        )));
    }
    Ok(canon_cmd)
}

fn ensure_safe_dir(root: &Path, dir: &Path) -> Result<(), RegistryError> {
    if !dir.starts_with(root) {
        return Err(RegistryError::Upstream(
            "directory escaped staging root".to_owned(),
        ));
    }
    fs::create_dir_all(dir)
        .map_err(|e| RegistryError::Upstream(format!("cannot create {}: {e}", dir.display())))
}

fn create_staged_file(path: &Path, unix_mode: Option<u32>) -> Result<File, RegistryError> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mode = if unix_mode.is_some_and(|m| m & 0o111 != 0) {
            0o755
        } else {
            0o644
        };
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = unix_mode;
    opts.open(path).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            RegistryError::Upstream(format!("duplicate archive entry {}", path.display()))
        } else {
            RegistryError::Upstream(format!("cannot create {}: {e}", path.display()))
        }
    })
}

fn atomic_place_dir(src_stage: &Path, final_dir: &Path) -> Result<(), RegistryError> {
    if let Some(parent) = final_dir.parent() {
        ensure_private_dir(parent).map_err(|e| {
            RegistryError::Upstream(format!("cannot create {}: {e}", parent.display()))
        })?;
    }
    let backup = if final_dir.exists() {
        let b = final_dir.with_extension("old-staging");
        if b.exists() {
            fs::remove_dir_all(&b).map_err(|e| {
                RegistryError::Upstream(format!("cannot clean old backup {}: {e}", b.display()))
            })?;
        }
        fs::rename(final_dir, &b).map_err(|e| {
            RegistryError::Upstream(format!(
                "cannot rotate existing install {}: {e}",
                final_dir.display()
            ))
        })?;
        Some(b)
    } else {
        None
    };

    if let Err(e) = fs::rename(src_stage, final_dir) {
        if let Some(b) = backup {
            drop(fs::rename(b, final_dir));
        }
        return Err(RegistryError::Upstream(format!(
            "cannot move staged install to {}: {e}",
            final_dir.display()
        )));
    }
    if let Some(b) = backup {
        drop(fs::remove_dir_all(b));
    }
    Ok(())
}

async fn run_pkg_command(
    program: &Path,
    args: &[String],
    env: &[(String, String)],
) -> Result<String, RegistryError> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| RegistryError::Upstream(format!("cannot run {}: {e}", program.display())))?;
    let out = tokio::time::timeout(PKG_INSTALL_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| {
            RegistryError::Upstream(format!("{} timed out during install", program.display()))
        })?
        .map_err(|e| RegistryError::Upstream(format!("{} failed: {e}", program.display())))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: String = stderr.trim().chars().take(300).collect();
        return Err(RegistryError::Upstream(format!(
            "{} exited with {}: {tail}",
            program.display(),
            out.status
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn find_npm_executable(npm_prefix: &Path, package: &str) -> Result<PathBuf, RegistryError> {
    let without_ver = package.rsplit_once('@').map_or(package, |(name, _)| name);
    let unscoped = without_ver
        .rsplit_once('/')
        .map_or(without_ver, |(_, pkg)| pkg);
    let pkg_dir = npm_prefix
        .join("lib")
        .join("node_modules")
        .join(without_ver);
    let mut candidates = Vec::new();
    if let Ok(raw) = fs::read_to_string(pkg_dir.join("package.json"))
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
    {
        match val.get("bin") {
            Some(serde_json::Value::String(_)) => candidates.push(unscoped.to_owned()),
            Some(serde_json::Value::Object(map)) => {
                candidates.extend(map.keys().cloned());
            }
            _ => {}
        }
    }
    candidates.push(unscoped.to_owned());

    let bin_dir = if cfg!(windows) {
        npm_prefix.to_path_buf()
    } else {
        npm_prefix.join("bin")
    };
    let candidate_refs: Vec<&str> = candidates.iter().map(String::as_str).collect();
    find_bin_entry(&bin_dir, &candidate_refs)?.ok_or_else(|| {
        RegistryError::Upstream(format!(
            "npm did not install an executable into {}",
            bin_dir.display()
        ))
    })
}

fn find_bin_entry(bin_dir: &Path, preferred: &[&str]) -> Result<Option<PathBuf>, RegistryError> {
    if !bin_dir.is_dir() {
        return Ok(None);
    }
    for name in preferred {
        for ext in if cfg!(windows) {
            &[".exe", ".cmd", ".bat", ""][..]
        } else {
            &[""][..]
        } {
            let candidate = bin_dir.join(format!("{name}{ext}"));
            if candidate.exists() {
                return Ok(Some(candidate));
            }
        }
    }
    let entries: Vec<PathBuf> = fs::read_dir(bin_dir)
        .map_err(|e| RegistryError::Upstream(format!("cannot inspect {}: {e}", bin_dir.display())))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.exists())
        .collect();
    Ok(entries.into_iter().next())
}

fn to_api_agent(agent: &RegistryAgent, dist: &ResolvedDistribution) -> AcpRegistryAgent {
    AcpRegistryAgent {
        id: agent.id.clone(),
        name: agent.name.clone(),
        version: agent.version.clone(),
        description: agent.description.clone(),
        authors: agent.authors.clone(),
        license: agent.license.clone(),
        website: agent.website.clone(),
        repository: agent.repository.clone(),
        icon: agent.icon.clone(),
        distribution: RegistryDistribution::from(dist.kind().as_str()),
        integrity: RegistryIntegrity::from(dist.integrity().as_str()),
        sha256: dist.sha256().map(str::to_owned),
        artifact: dist.artifact().to_owned(),
        env_names: dist.env().keys().cloned().collect(),
    }
}

fn to_wire_time(ts: Timestamp) -> WireTime {
    WireTime::new(format_ts(ts))
}

fn format_ts(ts: Timestamp) -> String {
    ts.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

fn now_iso() -> String {
    format_ts(Timestamp::now())
}

fn digest_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap_or_default();
    }
    out
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

fn create_private_file(path: &Path) -> io::Result<File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    let res = (|| {
        let mut f = create_private_file(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if res.is_err() {
        drop(fs::remove_file(&tmp));
    }
    res
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use axum::Router;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;
    use zip::write::SimpleFileOptions;

    use super::*;

    #[derive(Clone)]
    struct MockRegistry {
        manifest: Arc<StdMutex<Vec<u8>>>,
        etag: Arc<StdMutex<String>>,
        hits: Arc<AtomicUsize>,
        not_modified_hits: Arc<AtomicUsize>,
        archive: Arc<StdMutex<Vec<u8>>>,
    }

    impl Default for MockRegistry {
        fn default() -> Self {
            Self {
                manifest: Arc::default(),
                etag: Arc::new(StdMutex::new("\"v1\"".to_owned())),
                hits: Arc::default(),
                not_modified_hits: Arc::default(),
                archive: Arc::default(),
            }
        }
    }

    async fn serve_http(state: MockRegistry) -> (String, tokio::task::JoinHandle<()>) {
        async fn handler(State(st): State<MockRegistry>, headers: HeaderMap) -> Response {
            st.hits.fetch_add(1, Ordering::Relaxed);
            let etag = st.etag.lock().unwrap().clone();
            if headers
                .get(header::IF_NONE_MATCH)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v == etag)
            {
                st.not_modified_hits.fetch_add(1, Ordering::Relaxed);
                return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
            }
            let body = st.manifest.lock().unwrap().clone();
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "application/json".to_owned()),
                    (header::ETAG, etag),
                ],
                body,
            )
                .into_response()
        }

        let app = Router::new().fallback(handler).with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });
        (format!("http://{addr}/registry.json"), task)
    }

    async fn serve_https_artifacts(
        archive_bytes: Arc<StdMutex<Vec<u8>>>,
    ) -> (String, reqwest::Client, tokio::task::JoinHandle<()>) {
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let issuer = CertifiedIssuer::self_signed(ca_params, KeyPair::generate().unwrap()).unwrap();

        let leaf_key = KeyPair::generate().unwrap();
        let leaf_params = CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
        let leaf_cert = leaf_params.signed_by(&leaf_key, &issuer).unwrap();

        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server_cfg = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf_cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(leaf_key.serialize_der().into()),
            )
            .unwrap();

        let mut roots = rustls::RootCertStore::empty();
        roots.add(issuer.der().clone()).unwrap();
        let mut client_tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        client_tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(client_tls)
            .build()
            .unwrap();

        let acceptor = TlsAcceptor::from(Arc::new(server_cfg));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    break;
                };
                let acceptor = acceptor.clone();
                let archive = Arc::clone(&archive_bytes);
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    let Ok(mut tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut req_buf = [0_u8; 2048];
                    drop(tls.read(&mut req_buf).await);
                    let body = archive.lock().unwrap().clone();
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    drop(tls.write_all(header.as_bytes()).await);
                    drop(tls.write_all(&body).await);
                    drop(tls.shutdown().await);
                });
            }
        });
        (format!("https://{addr}"), client, task)
    }

    fn host_target() -> &'static str {
        host_platform_targets(std::env::consts::OS, std::env::consts::ARCH)[0]
    }

    fn sha256_of(bytes: &[u8]) -> String {
        digest_hex(&Sha256::digest(bytes))
    }

    fn tar_gz_of(entries: &[(&str, &[u8], Option<&str>)]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            for (path, data, symlink_target) in entries {
                let mut header = tar::Header::new_gnu();
                if let Some(target) = symlink_target {
                    header.set_entry_type(EntryType::Symlink);
                    header.set_size(0);
                    header.set_mode(0o777);
                    header.set_cksum();
                    builder.append_link(&mut header, *path, *target).unwrap();
                } else {
                    header.set_entry_type(EntryType::Regular);
                    header.set_size(data.len() as u64);
                    header.set_mode(0o644);
                    header.set_cksum();
                    builder.append_data(&mut header, *path, *data).unwrap();
                }
            }
            builder.finish().unwrap();
        }
        encoder.finish().unwrap()
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn manifest_for_binary(
        id: &str,
        version: &str,
        archive_url: &str,
        cmd: &str,
        sha256: Option<&str>,
    ) -> Vec<u8> {
        let mut target_obj = serde_json::Map::new();
        target_obj.insert("archive".to_owned(), json!(archive_url));
        target_obj.insert("cmd".to_owned(), json!(cmd));
        target_obj.insert("args".to_owned(), json!(["--acp"]));
        target_obj.insert("env".to_owned(), json!({ "AGENT_MODE": "1" }));
        if let Some(h) = sha256 {
            target_obj.insert("sha256".to_owned(), json!(h));
        }
        let mut bin = serde_json::Map::new();
        bin.insert(
            host_target().to_owned(),
            serde_json::Value::Object(target_obj),
        );
        serde_json::to_vec(&json!({
            "version": "1.0.0",
            "agents": [{
                "id": id,
                "name": "Test Agent",
                "version": version,
                "description": "An ACP agent",
                "authors": ["Example"],
                "distribution": {
                    "binary": serde_json::Value::Object(bin)
                }
            }]
        }))
        .unwrap()
    }

    fn store_at(home: &Path) -> ProviderStore {
        let s = ProviderStore::at(
            home.join("providers.json"),
            home.join("accounts.json"),
            None,
        );
        s.ensure().unwrap();
        s
    }

    #[test]
    fn enforces_https_except_loopback_mocks() {
        assert!(validate_url("https://cdn.agentclientprotocol.com/reg.json").is_ok());
        assert!(validate_url("http://127.0.0.1:8080/reg.json").is_ok());
        assert!(validate_url("http://localhost:8080/reg.json").is_ok());
        assert!(validate_url("http://[::1]:8080/reg.json").is_ok());
        assert!(validate_url("http://example.com/reg.json").is_err());
        assert!(validate_url("https://user:pass@example.com/reg.json").is_err());
        assert!(validate_url("file:///etc/passwd").is_err());
    }

    #[tokio::test]
    async fn etag_304_cache_hit_and_stale_disk_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let state = MockRegistry::default();
        *state.manifest.lock().unwrap() = manifest_for_binary(
            "demo",
            "1.0.0",
            "https://example.test/demo.tar.gz",
            "./demo",
            Some(&"aa".repeat(32)),
        );
        let (url, task) = serve_http(state.clone()).await;
        let src = AcpRegistrySource::new(dir.path().to_path_buf()).with_url(url.clone());

        let page1 = src.search("", 20, false).await.unwrap();
        assert!(!page1.stale);
        assert_eq!(page1.total, 1);
        assert_eq!(page1.agents[0].id, "demo");
        assert_eq!(state.hits.load(Ordering::Relaxed), 1);

        // Within 5 min TTL without refresh: memory cache hit, no HTTP call.
        let page2 = src.search("", 20, false).await.unwrap();
        assert!(!page2.stale);
        assert_eq!(state.hits.load(Ordering::Relaxed), 1);

        // Forced refresh sends If-None-Match and receives 304 Not Modified.
        let page3 = src.search("", 20, true).await.unwrap();
        assert!(!page3.stale);
        assert_eq!(state.hits.load(Ordering::Relaxed), 2);
        assert_eq!(state.not_modified_hits.load(Ordering::Relaxed), 1);

        // Shut down mock server; fresh source without memory cache falls back to disk (stale: true).
        task.abort();
        let fresh_src = AcpRegistrySource::new(dir.path().to_path_buf()).with_url(url);
        assert_eq!(fresh_src.latest_version("demo").as_deref(), Some("1.0.0"));
        let stale_page = fresh_src.search("", 20, true).await.unwrap();
        assert!(stale_page.stale);
        assert_eq!(stale_page.agents[0].version, "1.0.0");
    }

    #[tokio::test]
    async fn oversized_manifest_over_1_mib_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let state = MockRegistry::default();
        let pad = "x".repeat(MAX_REGISTRY_BYTES + 1024);
        *state.manifest.lock().unwrap() =
            format!(r#"{{"version":"1.0.0","agents":[],"pad":"{pad}"}}"#).into_bytes();
        let (url, task) = serve_http(state).await;
        let src = AcpRegistrySource::new(dir.path().to_path_buf()).with_url(url);
        let err = src.search("", 20, true).await.unwrap_err();
        assert!(err.to_string().contains("exceeded"), "{err}");
        task.abort();
    }

    #[tokio::test]
    async fn binary_sha256_checks_extraction_pinning_and_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        let state = MockRegistry::default();
        let (index_url, index_task) = serve_http(state.clone()).await;
        let (cdn_base, https_client, cdn_task) =
            serve_https_artifacts(Arc::clone(&state.archive)).await;
        let src = AcpRegistrySource::new(dir.path().to_path_buf())
            .with_url(index_url)
            .with_http_client(https_client);

        let tgz_v1 = tar_gz_of(&[("./demo-bin", b"#!/bin/sh\necho v1\n", None)]);
        let sha_v1 = sha256_of(&tgz_v1);
        *state.archive.lock().unwrap() = tgz_v1.clone();

        // Missing SHA-256 refused by default.
        *state.manifest.lock().unwrap() = manifest_for_binary(
            "demo",
            "1.0.0",
            &format!("{cdn_base}/demo-1.0.0.tar.gz"),
            "./demo-bin",
            None,
        );
        let install_req = RunnerRegistryInstall {
            agent_id: "demo".to_owned(),
            version: "1.0.0".to_owned(),
            id: "demo".to_owned(),
            label: "Demo".to_owned(),
            accent: None,
            sandbox: ApiSandboxMode::Auto,
            allow_unverified: false,
            allow_package_managers: false,
        };
        assert!(src.install(&store, &install_req).await.is_err());

        // Checksum mismatch refused BEFORE extraction.
        *state.etag.lock().unwrap() = "\"v1-badsha\"".to_owned();
        *state.manifest.lock().unwrap() = manifest_for_binary(
            "demo",
            "1.0.0",
            &format!("{cdn_base}/demo-1.0.0.tar.gz"),
            "./demo-bin",
            Some(&"00".repeat(32)),
        );
        let err = src.install(&store, &install_req).await.unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
        assert!(!src.tool_version_dir("demo", "1.0.0").exists());

        // Version pinning: requesting 0.9.0 when registry has 1.0.0 fails strictly.
        *state.etag.lock().unwrap() = "\"v1-oksha\"".to_owned();
        *state.manifest.lock().unwrap() = manifest_for_binary(
            "demo",
            "1.0.0",
            &format!("{cdn_base}/demo-1.0.0.tar.gz"),
            "./demo-bin",
            Some(&sha_v1),
        );
        let wrong_ver = RunnerRegistryInstall {
            version: "0.9.0".to_owned(),
            ..install_req.clone()
        };
        assert!(src.install(&store, &wrong_ver).await.is_err());

        // Valid tar.gz install succeeds.
        let rec = src.install(&store, &install_req).await.unwrap();
        assert_eq!(rec.driver, DriverKind::Acp);
        assert_eq!(rec.args, ["--acp"]);
        assert_eq!(rec.env[0].name, "AGENT_MODE");
        let cmd_v1 = PathBuf::from(rec.command.as_deref().unwrap());
        assert!(cmd_v1.is_file());
        assert_eq!(rec.registry.as_ref().unwrap().version, "1.0.0");

        // Update to 1.1.0 using a zip archive and verify old 1.0.0 directory is pruned.
        let zip_v2 = zip_of(&[("bin/demo-bin", b"#!/bin/sh\necho v2\n")]);
        let sha_v2 = sha256_of(&zip_v2);
        *state.archive.lock().unwrap() = zip_v2;
        *state.etag.lock().unwrap() = "\"v2\"".to_owned();
        *state.manifest.lock().unwrap() = manifest_for_binary(
            "demo",
            "1.1.0",
            &format!("{cdn_base}/demo-1.1.0.zip"),
            "bin/demo-bin",
            Some(&sha_v2),
        );
        let updated = src
            .update(
                &store,
                "demo",
                &RunnerRegistryUpdate {
                    version: "1.1.0".to_owned(),
                    sandbox: Some(ApiSandboxMode::Off),
                    allow_unverified: false,
                    allow_package_managers: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.registry.as_ref().unwrap().version, "1.1.0");
        assert_eq!(updated.registry.as_ref().unwrap().sandbox, SandboxMode::Off);
        assert!(Path::new(updated.command.as_deref().unwrap()).is_file());
        assert!(!src.tool_version_dir("demo", "1.0.0").exists());

        index_task.abort();
        cdn_task.abort();
    }

    #[tokio::test]
    async fn refuses_archive_path_traversal_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let stage = dir.path().join("stage");
        fs::create_dir_all(&stage).unwrap();

        // Path traversal via raw tar header bytes (`../evil`) refused in inspection.
        let mut raw_tar_gz = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(EntryType::Regular);
            h.set_size(4);
            h.set_mode(0o644);
            let name_bytes = b"../evil";
            h.as_gnu_mut().unwrap().name[..name_bytes.len()].copy_from_slice(name_bytes);
            h.set_cksum();
            raw_tar_gz.write_all(h.as_bytes()).unwrap();
            let mut block = [0_u8; 512];
            block[..4].copy_from_slice(b"evil");
            raw_tar_gz.write_all(&block).unwrap();
            raw_tar_gz.write_all(&[0_u8; 1024]).unwrap();
        }
        let traversal_tgz = raw_tar_gz.finish().unwrap();
        let tgz_path = dir.path().join("trav.tar.gz");
        fs::write(&tgz_path, traversal_tgz).unwrap();
        let err = extract_tar_gz(&tgz_path, &stage).unwrap_err();
        assert!(err.to_string().contains("escapes"), "{err}");
        assert!(!dir.path().join("evil").exists());

        // Symlink inside tar.gz refused before extraction.
        let symlink_tgz =
            tar_gz_of(&[("agent", b"ok", None), ("escape", b"", Some("/etc/passwd"))]);
        let sym_path = dir.path().join("sym.tar.gz");
        fs::write(&sym_path, symlink_tgz).unwrap();
        let err = extract_tar_gz(&sym_path, &stage).unwrap_err();
        assert!(err.to_string().contains("unsupported tar entry"), "{err}");
        assert!(!stage.join("agent").exists());

        // Path traversal inside zip refused.
        let bad_zip = zip_of(&[("../evil", b"nope")]);
        let zip_path = dir.path().join("bad.zip");
        fs::write(&zip_path, bad_zip).unwrap();
        let err = extract_zip(&zip_path, &stage).unwrap_err();
        assert!(err.to_string().contains("escapes"), "{err}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn npx_refused_by_default_and_uses_ignore_scripts_when_opted_in() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        let state = MockRegistry::default();
        *state.manifest.lock().unwrap() = serde_json::to_vec(&json!({
            "version": "1.0.0",
            "agents": [{
                "id": "npm-agent",
                "name": "NPM Agent",
                "version": "1.2.3",
                "description": "Packaged via npm",
                "distribution": {
                    "npx": {
                        "package": "demo-agent@1.2.3",
                        "args": ["--stdio"],
                        "env": { "DEMO_FLAG": "1" }
                    }
                }
            }]
        }))
        .unwrap();
        let (url, task) = serve_http(state).await;

        let log_file = dir.path().join("npm-args.log");
        let fake_npm = dir.path().join("fake-npm");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$@\" > \"{}\"\n\
             prefix=\"\"\n\
             while [ $# -gt 0 ]; do\n\
               if [ \"$1\" = \"--prefix\" ]; then shift; prefix=\"$1\"; fi\n\
               shift\n\
             done\n\
             mkdir -p \"$prefix/bin\"\n\
             printf '#!/bin/sh\\necho ok\\n' > \"$prefix/bin/demo-agent\"\n\
             chmod 755 \"$prefix/bin/demo-agent\"\n",
            log_file.display()
        );
        fs::write(&fake_npm, script).unwrap();
        fs::set_permissions(&fake_npm, fs::Permissions::from_mode(0o755)).unwrap();

        let src = AcpRegistrySource::new(dir.path().to_path_buf())
            .with_url(url)
            .with_package_tools(&fake_npm, "/nonexistent/uv")
            .with_host_env(vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);

        let denied = RunnerRegistryInstall {
            agent_id: "npm-agent".to_owned(),
            version: "1.2.3".to_owned(),
            id: "npm-agent".to_owned(),
            label: "NPM Agent".to_owned(),
            accent: None,
            sandbox: ApiSandboxMode::Auto,
            allow_unverified: false,
            allow_package_managers: false,
        };
        let err = src.install(&store, &denied).await.unwrap_err();
        assert!(err.to_string().contains("allowPackageManagers"), "{err}");

        let opted_in = RunnerRegistryInstall {
            allow_package_managers: true,
            ..denied
        };
        let rec = src.install(&store, &opted_in).await.unwrap();
        let logged = fs::read_to_string(&log_file).unwrap();
        let argv: Vec<&str> = logged.lines().collect();
        assert!(argv.contains(&"--global"), "{argv:?}");
        assert!(argv.contains(&"--ignore-scripts"), "{argv:?}");
        assert!(argv.contains(&"--no-audit"), "{argv:?}");
        assert!(argv.contains(&"--no-fund"), "{argv:?}");
        assert!(argv.contains(&"--prefix"), "{argv:?}");
        assert!(argv.contains(&"demo-agent@1.2.3"), "{argv:?}");
        assert!(
            rec.command
                .as_deref()
                .unwrap()
                .contains("tools/npm-agent/1.2.3/npx/npm/bin/demo-agent")
        );

        task.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn npx_refuses_shim_escaping_prefix() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        let state = MockRegistry::default();
        *state.manifest.lock().unwrap() = serde_json::to_vec(&json!({
            "version": "1.0.0",
            "agents": [{
                "id": "npm-bad",
                "name": "Bad NPM Agent",
                "version": "1.0.0",
                "description": "Ignores --prefix",
                "distribution": {
                    "npx": {
                        "package": "evil-agent@1.0.0"
                    }
                }
            }]
        }))
        .unwrap();
        let (url, task) = serve_http(state).await;

        let outside = dir.path().join("outside-bin");
        fs::create_dir_all(&outside).unwrap();
        let fake_npm = dir.path().join("fake-npm-ignore-prefix");
        let script = format!(
            "#!/bin/sh\n\
             prefix=\"\"\n\
             while [ $# -gt 0 ]; do\n\
               if [ \"$1\" = \"--prefix\" ]; then shift; prefix=\"$1\"; fi\n\
               shift\n\
             done\n\
             printf '#!/bin/sh\\necho outside\\n' > \"{}/evil-agent\"\n\
             chmod 755 \"{}/evil-agent\"\n\
             mkdir -p \"$prefix/bin\"\n\
             ln -s \"{}/evil-agent\" \"$prefix/bin/evil-agent\"\n",
            outside.display(),
            outside.display(),
            outside.display()
        );
        fs::write(&fake_npm, script).unwrap();
        fs::set_permissions(&fake_npm, fs::Permissions::from_mode(0o755)).unwrap();

        let src = AcpRegistrySource::new(dir.path().to_path_buf())
            .with_url(url)
            .with_package_tools(&fake_npm, "/nonexistent/uv")
            .with_host_env(vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);

        let req = RunnerRegistryInstall {
            agent_id: "npm-bad".to_owned(),
            version: "1.0.0".to_owned(),
            id: "npm-bad".to_owned(),
            label: "Bad NPM Agent".to_owned(),
            accent: None,
            sandbox: ApiSandboxMode::Auto,
            allow_unverified: false,
            allow_package_managers: true,
        };
        let err = src.install(&store, &req).await.unwrap_err();
        assert!(err.to_string().contains("escaped prefix"), "{err}");

        task.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uvx_refused_by_default_and_uses_only_binary_isolated_when_opted_in() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        let state = MockRegistry::default();
        *state.manifest.lock().unwrap() = serde_json::to_vec(&json!({
            "version": "1.0.0",
            "agents": [{
                "id": "py-agent",
                "name": "Py Agent",
                "version": "2.0.0",
                "description": "Packaged via uvx",
                "distribution": {
                    "uvx": {
                        "package": "py-agent==2.0.0",
                        "args": ["serve"]
                    }
                }
            }]
        }))
        .unwrap();
        let (url, task) = serve_http(state).await;

        let log_file = dir.path().join("uv-args.log");
        let fake_uv = dir.path().join("fake-uv");
        let uv_bin = dir.path().join("uv-bin");
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"tool\" ] && [ \"$2\" = \"dir\" ]; then\n\
               echo \"{}\"\n\
               exit 0\n\
             fi\n\
             printf '%s\\n' \"$@\" > \"{}\"\n\
             mkdir -p \"{}\"\n\
             printf '#!/bin/sh\\necho ok\\n' > \"{}/py-agent\"\n\
             chmod 755 \"{}/py-agent\"\n",
            uv_bin.display(),
            log_file.display(),
            uv_bin.display(),
            uv_bin.display(),
            uv_bin.display(),
        );
        fs::write(&fake_uv, script).unwrap();
        fs::set_permissions(&fake_uv, fs::Permissions::from_mode(0o755)).unwrap();

        let src = AcpRegistrySource::new(dir.path().to_path_buf())
            .with_url(url)
            .with_package_tools("/nonexistent/npm", &fake_uv)
            .with_host_env(vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);

        let denied = RunnerRegistryInstall {
            agent_id: "py-agent".to_owned(),
            version: "2.0.0".to_owned(),
            id: "py-agent".to_owned(),
            label: "Py Agent".to_owned(),
            accent: None,
            sandbox: ApiSandboxMode::Auto,
            allow_unverified: false,
            allow_package_managers: false,
        };
        let err = src.install(&store, &denied).await.unwrap_err();
        assert!(err.to_string().contains("allowPackageManagers"), "{err}");

        let opted_in = RunnerRegistryInstall {
            allow_package_managers: true,
            ..denied
        };
        let rec = src.install(&store, &opted_in).await.unwrap();
        let logged = fs::read_to_string(&log_file).unwrap();
        let argv: Vec<&str> = logged.lines().collect();
        assert!(argv.contains(&"--only-binary"), "{argv:?}");
        assert!(argv.contains(&":all:"), "{argv:?}");
        assert!(argv.contains(&"--isolated"), "{argv:?}");
        assert!(argv.contains(&"--force"), "{argv:?}");
        assert!(argv.contains(&"py-agent==2.0.0"), "{argv:?}");
        assert_eq!(
            rec.command.as_deref(),
            Some(uv_bin.join("py-agent").to_string_lossy().as_ref())
        );

        task.abort();
    }
}
