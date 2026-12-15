//! Host lifecycle integration built on `opensecond-install`: OpenSecond's three-plane
//! `AppSpec` layout across Linux, macOS, and Windows, receipt-driven `doctor`
//! inspection, and atomic migration planning.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use opensecond_install::adapters::{launchd, native_messaging, systemd};
use opensecond_install::error::PlanError;
use opensecond_install::{
    Action, AppId, AppSpec, BinaryPlane, Browser, BrowserTarget, CliShimSpec, DataTransfer,
    Diagnostic, DiagnosticKind, DoctorReport, FileContent, FileMode, HooksPlane, HostPath,
    HostView, InstallReceipt, LegacyUnitSpec, ManagedEntryKind, ManagedExecutable, ManagedTarget,
    MigrateError, MigrationSpec, NativeMessagingSpec, Platform, RestartPolicy, ServiceSpec,
    Severity, SliceSpec, StatePlane, TransferKind, UninstallError, WindowsServiceMode,
};

use crate::exit::{CliError, Exit};

/// Application identifier recorded in `AppSpec` and `InstallReceipt`.
pub(crate) const APP_ID: &str = "opensecond";

/// Human-readable application name.
pub(crate) const DISPLAY_NAME: &str = "OpenSecond";

/// Current Plane 3 user-state schema version.
pub(crate) const STATE_SCHEMA_VERSION: u32 = 1;

/// Filename of the installation receipt stored inside `state_dir`.
pub(crate) const RECEIPT_FILENAME: &str = "install-receipt.json";

/// Filename of the idempotent migration phase marker stored inside `state_dir`.
pub(crate) const MIGRATION_MARKER_FILENAME: &str = "migration-marker.json";

/// Optional non-secret host vault posture manifest filename stored inside `state_dir` or `config_dir`.
pub(crate) const VAULT_POSTURE_FILENAME: &str = "vault-posture.json";

/// Supervisor unit identifier on Linux and Windows.
pub(crate) const SERVICE_UNIT_NAME: &str = "opensecond";

/// Reverse-DNS `LaunchAgent` label on macOS.
pub(crate) const SERVICE_LABEL: &str = "dev.opensecond.daemon";

/// Systemd resource-control slice identifier on Linux.
pub(crate) const SLICE_NAME: &str = "app-opensecond";

/// Browser Native Messaging host identifier.
pub(crate) const NATIVE_MESSAGING_HOST_NAME: &str = "dev.opensecond.host";

/// Environment variable overriding the Plane 3 runtime state directory.
pub(crate) const STATE_DIR_VAR: &str = "OPENSECOND_STATE_DIR";

/// Environment snapshot used to resolve default host directories deterministically.
#[derive(Debug, Clone, Default)]
pub(crate) struct HostEnv {
    /// User home directory (`HOME`).
    pub(crate) home: Option<PathBuf>,
    /// Linux `XDG_DATA_HOME`.
    pub(crate) xdg_data_home: Option<PathBuf>,
    /// Linux `XDG_CONFIG_HOME`.
    pub(crate) xdg_config_home: Option<PathBuf>,
    /// Linux `XDG_STATE_HOME`.
    pub(crate) xdg_state_home: Option<PathBuf>,
    /// Linux `XDG_CACHE_HOME`.
    pub(crate) xdg_cache_home: Option<PathBuf>,
    /// Windows `LOCALAPPDATA`.
    pub(crate) local_app_data: Option<PathBuf>,
    /// Windows `APPDATA`.
    pub(crate) app_data: Option<PathBuf>,
    /// Windows `USERPROFILE`.
    pub(crate) user_profile: Option<PathBuf>,
    /// Override from `OPENSECOND_STATE_DIR`.
    pub(crate) state_dir_override: Option<PathBuf>,
}

impl HostEnv {
    /// Reads relevant directory environment variables from the current process.
    pub(crate) fn from_system() -> Self {
        Self {
            home: non_empty_env("HOME"),
            xdg_data_home: non_empty_env("XDG_DATA_HOME"),
            xdg_config_home: non_empty_env("XDG_CONFIG_HOME"),
            xdg_state_home: non_empty_env("XDG_STATE_HOME"),
            xdg_cache_home: non_empty_env("XDG_CACHE_HOME"),
            local_app_data: non_empty_env("LOCALAPPDATA"),
            app_data: non_empty_env("APPDATA"),
            user_profile: non_empty_env("USERPROFILE"),
            state_dir_override: non_empty_env(STATE_DIR_VAR),
        }
    }
}

/// Optional CLI flag overrides for OpenSecond's three-plane host directories.
#[derive(Debug, Clone, Default)]
pub(crate) struct LayoutOverrides {
    /// Override for Plane 1 `bin_dir`.
    pub(crate) bin_dir: Option<PathBuf>,
    /// Override for Plane 3 `data_dir`.
    pub(crate) data_dir: Option<PathBuf>,
    /// Override for Plane 3 `config_dir`.
    pub(crate) config_dir: Option<PathBuf>,
    /// Override for Plane 3 `state_dir`.
    pub(crate) state_dir: Option<PathBuf>,
    /// Override for Plane 3 `cache_dir`.
    pub(crate) cache_dir: Option<PathBuf>,
    /// Override for Plane 2 `unit_dir`.
    pub(crate) unit_dir: Option<PathBuf>,
    /// Override for Plane 2 CLI symlink directory.
    pub(crate) shim_dir: Option<PathBuf>,
    /// Disable creating a CLI symlink shim.
    pub(crate) no_shim: bool,
}

/// Resolved three-plane target directories for a host platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostLayout {
    /// Target operating system platform.
    pub(crate) platform: Platform,
    /// Plane 1 immutable executable directory.
    pub(crate) bin_dir: HostPath,
    /// Plane 3 long-lived user data and secrets directory.
    pub(crate) data_dir: HostPath,
    /// Plane 3 user configuration directory.
    pub(crate) config_dir: HostPath,
    /// Plane 3 runtime state, logs, and receipt directory.
    pub(crate) state_dir: HostPath,
    /// Plane 3 rebuildable cache directory.
    pub(crate) cache_dir: HostPath,
    /// Plane 2 service unit / `LaunchAgent` / task definition directory.
    pub(crate) unit_dir: HostPath,
    /// Optional Plane 2 CLI symlink directory.
    pub(crate) shim_dir: Option<HostPath>,
    /// Optional user home directory for resolving default browser Native Messaging folders.
    pub(crate) browser_home: Option<HostPath>,
}

impl HostLayout {
    /// Resolves the canonical OpenSecond three-plane directory layout for `platform`.
    pub(crate) fn resolve(
        platform: Platform,
        env: &HostEnv,
        overrides: &LayoutOverrides,
    ) -> Result<Self, CliError> {
        match platform {
            Platform::Linux => Self::resolve_linux(env, overrides),
            Platform::MacOs => Self::resolve_macos(env, overrides),
            Platform::Windows => Self::resolve_windows(env, overrides),
        }
    }

    fn resolve_linux(env: &HostEnv, overrides: &LayoutOverrides) -> Result<Self, CliError> {
        let data_base = || {
            env_or_home(
                env.xdg_data_home.as_deref(),
                env.home.as_deref(),
                ".local/share",
            )
        };
        let config_base = || {
            env_or_home(
                env.xdg_config_home.as_deref(),
                env.home.as_deref(),
                ".config",
            )
        };
        let state_base = || {
            env_or_home(
                env.xdg_state_home.as_deref(),
                env.home.as_deref(),
                ".local/state",
            )
        };
        let cache_base =
            || env_or_home(env.xdg_cache_home.as_deref(), env.home.as_deref(), ".cache");

        let bin_dir = resolve_override(overrides.bin_dir.as_deref(), || {
            join_host(&data_base()?, &format!("{APP_ID}/bin"))
        })?;
        let data_dir = resolve_override(overrides.data_dir.as_deref(), || {
            join_host(&data_base()?, &format!("{APP_ID}/data"))
        })?;
        let config_dir = resolve_override(overrides.config_dir.as_deref(), || {
            join_host(&config_base()?, APP_ID)
        })?;
        let state_dir = resolve_override(
            overrides
                .state_dir
                .as_deref()
                .or(env.state_dir_override.as_deref()),
            || join_host(&state_base()?, APP_ID),
        )?;
        let cache_dir = resolve_override(overrides.cache_dir.as_deref(), || {
            join_host(&cache_base()?, APP_ID)
        })?;
        let unit_dir = resolve_override(overrides.unit_dir.as_deref(), || {
            join_host(&config_base()?, "systemd/user")
        })?;
        let shim_dir = resolve_shim_dir(overrides, || {
            let home = require_home(env.home.as_deref())?;
            join_host(&home, ".local/bin")
        })?;
        let browser_home = env.home.as_deref().map(resolve_host_path).transpose()?;

        Ok(Self {
            platform: Platform::Linux,
            bin_dir,
            data_dir,
            config_dir,
            state_dir,
            cache_dir,
            unit_dir,
            shim_dir,
            browser_home,
        })
    }

    fn resolve_macos(env: &HostEnv, overrides: &LayoutOverrides) -> Result<Self, CliError> {
        let app_support = || {
            let home = require_home(env.home.as_deref())?;
            join_host(
                &home,
                &format!("Library/Application Support/{DISPLAY_NAME}"),
            )
        };

        let bin_dir = resolve_override(overrides.bin_dir.as_deref(), || {
            join_host(&app_support()?, "bin")
        })?;
        let data_dir = resolve_override(overrides.data_dir.as_deref(), || {
            join_host(&app_support()?, "data")
        })?;
        let config_dir = resolve_override(overrides.config_dir.as_deref(), || {
            join_host(&app_support()?, "config")
        })?;
        let state_dir = resolve_override(
            overrides
                .state_dir
                .as_deref()
                .or(env.state_dir_override.as_deref()),
            || join_host(&app_support()?, "state"),
        )?;
        let cache_dir = resolve_override(overrides.cache_dir.as_deref(), || {
            let home = require_home(env.home.as_deref())?;
            join_host(&home, &format!("Library/Caches/{DISPLAY_NAME}"))
        })?;
        let unit_dir = resolve_override(overrides.unit_dir.as_deref(), || {
            let home = require_home(env.home.as_deref())?;
            join_host(&home, "Library/LaunchAgents")
        })?;
        let shim_dir = resolve_shim_dir(overrides, || {
            let home = require_home(env.home.as_deref())?;
            join_host(&home, ".local/bin")
        })?;
        let browser_home = env.home.as_deref().map(resolve_host_path).transpose()?;

        Ok(Self {
            platform: Platform::MacOs,
            bin_dir,
            data_dir,
            config_dir,
            state_dir,
            cache_dir,
            unit_dir,
            shim_dir,
            browser_home,
        })
    }

    fn resolve_windows(env: &HostEnv, overrides: &LayoutOverrides) -> Result<Self, CliError> {
        let profile = || {
            env.user_profile
                .as_deref()
                .or(env.home.as_deref())
                .map(resolve_host_path)
                .transpose()?
                .ok_or_else(|| {
                    CliError::failed("This computer has no USERPROFILE or HOME directory.")
                        .with_fix("Set USERPROFILE or pass explicit directory flags.")
                })
        };
        let local_base = || {
            env_or_home(
                env.local_app_data.as_deref(),
                env.user_profile.as_deref().or(env.home.as_deref()),
                "AppData/Local",
            )
        };
        let roaming_base = || {
            env_or_home(
                env.app_data.as_deref(),
                env.user_profile.as_deref().or(env.home.as_deref()),
                "AppData/Roaming",
            )
        };

        let bin_dir = resolve_override(overrides.bin_dir.as_deref(), || {
            join_host(&local_base()?, &format!("{DISPLAY_NAME}/bin"))
        })?;
        let data_dir = resolve_override(overrides.data_dir.as_deref(), || {
            join_host(&roaming_base()?, &format!("{DISPLAY_NAME}/data"))
        })?;
        let config_dir = resolve_override(overrides.config_dir.as_deref(), || {
            join_host(&roaming_base()?, &format!("{DISPLAY_NAME}/config"))
        })?;
        let state_dir = resolve_override(
            overrides
                .state_dir
                .as_deref()
                .or(env.state_dir_override.as_deref()),
            || join_host(&local_base()?, &format!("{DISPLAY_NAME}/state")),
        )?;
        let cache_dir = resolve_override(overrides.cache_dir.as_deref(), || {
            join_host(&local_base()?, &format!("{DISPLAY_NAME}/cache"))
        })?;
        let unit_dir = resolve_override(overrides.unit_dir.as_deref(), || {
            join_host(&local_base()?, &format!("{DISPLAY_NAME}/units"))
        })?;
        let shim_dir = if overrides.no_shim {
            None
        } else {
            overrides
                .shim_dir
                .as_deref()
                .map(resolve_host_path)
                .transpose()?
        };
        let browser_home = profile().ok();

        Ok(Self {
            platform: Platform::Windows,
            bin_dir,
            data_dir,
            config_dir,
            state_dir,
            cache_dir,
            unit_dir,
            shim_dir,
            browser_home,
        })
    }

    /// Returns `<state_dir>/install-receipt.json`.
    pub(crate) fn receipt_path(&self) -> Result<HostPath, CliError> {
        join_host(&self.state_dir, RECEIPT_FILENAME)
    }
}

/// Resolves the default `state_dir` for `platform` using `env` and `OPENSECOND_STATE_DIR`.
pub(crate) fn default_state_dir(platform: Platform, env: &HostEnv) -> Result<HostPath, CliError> {
    if let Some(dir) = env.state_dir_override.as_deref() {
        return resolve_host_path(dir);
    }
    match platform {
        Platform::Linux => {
            let base = env_or_home(
                env.xdg_state_home.as_deref(),
                env.home.as_deref(),
                ".local/state",
            )?;
            join_host(&base, APP_ID)
        }
        Platform::MacOs => {
            let home = require_home(env.home.as_deref())?;
            join_host(
                &home,
                &format!("Library/Application Support/{DISPLAY_NAME}/state"),
            )
        }
        Platform::Windows => {
            let base = env_or_home(
                env.local_app_data.as_deref(),
                env.user_profile.as_deref().or(env.home.as_deref()),
                "AppData/Local",
            )?;
            join_host(&base, &format!("{DISPLAY_NAME}/state"))
        }
    }
}

/// Resolves `install-receipt.json` from an explicit `--state-dir` override or platform defaults.
pub(crate) fn resolve_receipt_path(
    platform: Platform,
    env: &HostEnv,
    state_dir_override: Option<&Path>,
) -> Result<HostPath, CliError> {
    let state_dir = match state_dir_override {
        Some(dir) => resolve_host_path(dir)?,
        None => default_state_dir(platform, env)?,
    };
    join_host(&state_dir, RECEIPT_FILENAME)
}

/// Returns `base` with a platform executable suffix (`.exe` on Windows).
pub(crate) fn exe_name(platform: Platform, base: &str) -> String {
    match platform {
        Platform::Windows => format!("{base}.exe"),
        Platform::Linux | Platform::MacOs => base.to_owned(),
    }
}

/// Normalizes a filesystem path (joining relative paths onto the current working directory) into
/// a validated `HostPath`.
pub(crate) fn resolve_host_path(path: &Path) -> Result<HostPath, CliError> {
    match HostPath::from_std_path(path) {
        Ok(host_path) => Ok(host_path),
        Err(opensecond_install::PathError::NotAbsolute { .. }) => {
            let cwd = std::env::current_dir().map_err(|err| {
                CliError::failed(format!("cannot determine current directory: {err}"))
            })?;
            HostPath::from_std_path(&cwd.join(path))
                .map_err(|err| CliError::usage(format!("invalid path {}: {err}", path.display())))
        }
        Err(err) => Err(CliError::usage(format!(
            "invalid path {}: {err}",
            path.display()
        ))),
    }
}

/// Reads the SHA-256 digest of an existing host file and returns a `FileContent::CopyFrom` source.
pub(crate) fn copy_from_host_file(
    source: HostPath,
    host: &impl HostView,
) -> Result<FileContent, CliError> {
    let sha256 = host
        .file_hash(&source)
        .map_err(|err| CliError::failed(format!("cannot inspect `{source}`: {err}")))?
        .ok_or_else(|| {
            CliError::new(
                Exit::NotFound,
                format!("executable `{source}` does not exist"),
            )
            .with_fix("Verify the binary path or pass `--server-bin <PATH>`.")
        })?;
    Ok(FileContent::CopyFrom { source, sha256 })
}

/// Resolves the running `opensecond` binary into a `FileContent::CopyFrom` entry.
pub(crate) fn resolve_current_cli_content(host: &impl HostView) -> Result<FileContent, CliError> {
    let exe = std::env::current_exe().map_err(|err| {
        CliError::failed(format!(
            "cannot locate current `opensecond` executable: {err}"
        ))
    })?;
    let path = resolve_host_path(&exe)?;
    copy_from_host_file(path, host)
}

/// Resolves an optional `--server-bin` executable path into a `FileContent::CopyFrom` entry.
pub(crate) fn resolve_optional_server_content(
    server_bin: Option<&Path>,
    host: &impl HostView,
) -> Result<Option<FileContent>, CliError> {
    server_bin
        .map(|path| copy_from_host_file(resolve_host_path(path)?, host))
        .transpose()
}

/// Formats one `opensecond_install::Action` as a concise human-readable line.
pub(crate) fn describe_action(action: &Action) -> String {
    match action {
        Action::EnsureDir { path, mode } => format!("ensure dir {path} ({mode})"),
        Action::WriteFile {
            path,
            mode,
            description,
            ..
        } => format!("write {path} ({mode}, {description})"),
        Action::RemoveFile { path, description } => {
            format!("remove file {path} ({description})")
        }
        Action::RemoveDir {
            path,
            recursive,
            description,
        } => {
            let scope = if *recursive { "recursive" } else { "empty" };
            format!("remove {scope} dir {path} ({description})")
        }
        Action::CreateSymlink {
            link_path,
            target,
            description,
        } => format!("symlink {link_path} -> {target} ({description})"),
        Action::RemoveSymlink {
            link_path,
            description,
        } => format!("remove symlink {link_path} ({description})"),
        Action::EnableService {
            unit_name,
            unit_path,
        } => format!("enable & start service {unit_name} ({unit_path})"),
        Action::DisableService { unit_name } => format!("disable service {unit_name}"),
        Action::StopService { unit_name } => format!("stop service {unit_name}"),
        Action::RegisterNativeMessaging {
            browser,
            host_name,
            manifest_path,
            ..
        } => format!("register native messaging {host_name} for {browser} at {manifest_path}"),
        Action::UnregisterNativeMessaging {
            browser,
            host_name,
            manifest_path,
        } => format!("unregister native messaging {host_name} for {browser} at {manifest_path}"),
        Action::RetireLegacyUnit {
            unit_name,
            unit_path,
        } => match unit_path {
            Some(path) => format!("retire legacy unit {unit_name} ({path})"),
            None => format!("retire legacy unit {unit_name}"),
        },
    }
}

/// Returns the current Unix timestamp in seconds.
pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_secs())
}

/// Inputs used to construct OpenSecond's validated three-plane `AppSpec`.
#[derive(Debug, Clone)]
pub(crate) struct AppSpecRequest {
    /// Semantic or build version string.
    pub(crate) version: String,
    /// Target host layout.
    pub(crate) layout: HostLayout,
    /// Content source for the `opensecond` CLI executable.
    pub(crate) cli_content: FileContent,
    /// Optional content source for `opensecond-server`.
    pub(crate) server_content: Option<FileContent>,
    /// Whether to install the single root supervisor daemon (`ServiceSpec`).
    pub(crate) include_service: bool,
    /// Chromium-family extension origins (`chrome-extension://.../`).
    pub(crate) native_messaging_origins: Vec<String>,
    /// Firefox extension IDs (`addon@example.org`).
    pub(crate) native_messaging_firefox_ids: Vec<String>,
    /// Explicit browser filter for Native Messaging manifests.
    pub(crate) native_messaging_browsers: Vec<Browser>,
    /// Generic legacy service unit identifiers to stop, disable, and retire.
    pub(crate) retire_units: Vec<String>,
}

/// Builds and validates OpenSecond's three-plane `AppSpec`.
pub(crate) fn build_app_spec(req: &AppSpecRequest) -> Result<AppSpec, CliError> {
    let platform = req.layout.platform;
    let receipt_path = req.layout.receipt_path()?;
    let cli_name = exe_name(platform, "opensecond");
    let cli_target = join_host(&req.layout.bin_dir, &cli_name)?;

    let mut executables = vec![ManagedExecutable {
        name: cli_name,
        content: req.cli_content.clone(),
        mode: FileMode::Executable,
    }];
    if let Some(server_content) = &req.server_content {
        executables.push(ManagedExecutable {
            name: exe_name(platform, "opensecond-server"),
            content: server_content.clone(),
            mode: FileMode::Executable,
        });
    }

    let service = if req.include_service {
        Some(build_service_spec(
            platform,
            &req.layout.bin_dir,
            &req.layout.unit_dir,
            &req.layout.state_dir,
            SERVICE_UNIT_NAME,
            SERVICE_LABEL,
            platform == Platform::Linux,
            WindowsServiceMode::TaskScheduler,
        )?)
    } else {
        None
    };

    let cli_shims = build_cli_shims(&req.layout, &cli_target)?;
    let native_messaging = build_native_messaging_specs(req, &cli_target)?;
    let legacy_units = build_legacy_units(platform, &req.layout.unit_dir, &req.retire_units)?;

    let spec = AppSpec {
        app_id: AppId::new(APP_ID).map_err(|err| CliError::failed(err.to_string()))?,
        display_name: DISPLAY_NAME.to_owned(),
        version: req.version.clone(),
        platform,
        receipt_path,
        binaries: BinaryPlane {
            bin_dir: req.layout.bin_dir.clone(),
            executables,
        },
        hooks: HooksPlane {
            service,
            native_messaging,
            cli_shims,
            url_schemes: Vec::new(),
            legacy_units,
            legacy_paths: Vec::new(),
        },
        state: StatePlane {
            data_dir: req.layout.data_dir.clone(),
            config_dir: req.layout.config_dir.clone(),
            state_dir: req.layout.state_dir.clone(),
            cache_dir: req.layout.cache_dir.clone(),
            schema_version: STATE_SCHEMA_VERSION,
        },
    };
    spec.validate()
        .map_err(|err| CliError::usage(format!("invalid host install spec: {err}")))?;
    Ok(spec)
}

/// Reads and parses `install-receipt.json` if present and valid UTF-8/JSON.
pub(crate) fn load_install_receipt(
    receipt_path: &HostPath,
    host: &impl HostView,
) -> Option<InstallReceipt> {
    let bytes = host.read_file(receipt_path).ok()??;
    let text = std::str::from_utf8(&bytes).ok()?;
    InstallReceipt::from_json(text).ok()
}

/// Runs receipt-driven local host diagnostics without mutating `host`.
pub(crate) fn diagnose_host(
    receipt_path: &HostPath,
    host: &impl HostView,
) -> Result<DoctorReport, CliError> {
    let Some(bytes) = host
        .read_file(receipt_path)
        .map_err(|err| CliError::failed(format!("cannot read `{receipt_path}`: {err}")))?
    else {
        return Ok(DoctorReport {
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                kind: DiagnosticKind::MissingReceipt {
                    path: receipt_path.clone(),
                },
                message: format!("install receipt is missing at `{receipt_path}`"),
            }],
        });
    };

    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(err) => {
            return Ok(DoctorReport {
                diagnostics: vec![Diagnostic {
                    severity: Severity::Error,
                    kind: DiagnosticKind::CorruptReceipt {
                        path: receipt_path.clone(),
                        message: err.to_string(),
                    },
                    message: format!("install receipt `{receipt_path}` is not UTF-8: {err}"),
                }],
            });
        }
    };

    let receipt = match InstallReceipt::from_json(text) {
        Ok(receipt) => receipt,
        Err(err) => {
            return Ok(DoctorReport {
                diagnostics: vec![Diagnostic {
                    severity: Severity::Error,
                    kind: DiagnosticKind::CorruptReceipt {
                        path: receipt_path.clone(),
                        message: err.to_string(),
                    },
                    message: format!("install receipt `{receipt_path}` is invalid: {err}"),
                }],
            });
        }
    };

    let spec = spec_from_receipt(&receipt)?;
    let mut report = opensecond_install::doctor(&spec, host).map_err(|err| map_plan_error(&err))?;
    inspect_receipt_native_messaging(&receipt, host, &mut report)?;
    Ok(report)
}

/// Inputs for building an atomic, snapshot-backed `MigrationSpec`.
#[derive(Debug, Clone)]
pub(crate) struct MigrationRequest {
    /// Legacy data or application directory to migrate from (`--from`).
    pub(crate) from_dir: HostPath,
    /// Optional explicit previous application identifier.
    pub(crate) from_app_id: Option<String>,
    /// Optional explicit migration identifier.
    pub(crate) migration_id: Option<String>,
    /// Optional explicit snapshot backup directory.
    pub(crate) snapshot_dir: Option<HostPath>,
    /// Validated target three-plane specification.
    pub(crate) to_spec: AppSpec,
}

/// Builds a `MigrationSpec` transferring user state from `req.from_dir` into `req.to_spec`.
pub(crate) fn build_migration_spec(
    req: &MigrationRequest,
    host: &impl HostView,
) -> Result<MigrationSpec, CliError> {
    let from_app_id = resolve_from_app_id(&req.from_dir, req.from_app_id.as_deref())?;
    let migration_id = req
        .migration_id
        .clone()
        .unwrap_or_else(|| format!("{from_app_id}-to-{APP_ID}-v{STATE_SCHEMA_VERSION}"));
    let snapshot_dir = match &req.snapshot_dir {
        Some(dir) => dir.clone(),
        None => join_host(
            &req.to_spec.state.state_dir,
            &format!("snapshots/{migration_id}"),
        )?,
    };
    let marker_path = join_host(&req.to_spec.state.state_dir, MIGRATION_MARKER_FILENAME)?;
    let data_transfers = collect_migration_transfers(&req.from_dir, &req.to_spec.state, host)?;
    let health_check_unit = req
        .to_spec
        .hooks
        .service
        .as_ref()
        .map(|svc| svc.unit_name.clone());

    Ok(MigrationSpec {
        migration_id,
        from_app_id,
        from_schema_version: 1,
        legacy_units_to_stop: req.to_spec.hooks.legacy_units.clone(),
        to_spec: req.to_spec.clone(),
        snapshot_dir,
        marker_path,
        data_transfers,
        health_check_unit,
    })
}

/// Converts a `opensecond_install::PlanError` into a `CliError` with an actionable fix hint.
pub(crate) fn map_plan_error(err: &PlanError) -> CliError {
    match err {
        PlanError::Validation(_) => CliError::usage(err.to_string()),
        PlanError::UnmanagedConflict { .. } => CliError::failed(err.to_string()).with_fix(
            "Re-run with `--overwrite` to adopt unmanaged target paths, or move them aside.",
        ),
        PlanError::Receipt(_) => CliError::failed(err.to_string()).with_fix(
            "Repair or remove the corrupt `install-receipt.json`, or re-run with `--overwrite`.",
        ),
        _ => CliError::failed(err.to_string()),
    }
}

/// Converts a `opensecond_install::UninstallError` into a `CliError`.
pub(crate) fn map_uninstall_error(err: &UninstallError) -> CliError {
    match err {
        UninstallError::MissingReceipt { .. } => CliError::new(Exit::NotFound, err.to_string())
            .with_fix(
                "Pass `--state-dir <DIR>` containing `install-receipt.json`, or run `opensecond install` first.",
            ),
        _ => CliError::failed(err.to_string()),
    }
}

/// Converts a `opensecond_install::MigrateError` into a `CliError`.
pub(crate) fn map_migrate_error(err: &MigrateError) -> CliError {
    match err {
        MigrateError::InvalidSpec { .. } | MigrateError::Validation(_) => {
            CliError::usage(err.to_string())
        }
        MigrateError::MissingSource { .. } => CliError::new(Exit::NotFound, err.to_string())
            .with_fix("Verify the `--from <DIR>` path exists and is readable."),
        MigrateError::Plan(plan_err) => map_plan_error(plan_err),
        _ => CliError::failed(err.to_string()),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "single shared ServiceSpec builder keeps install and receipt-doctor rendering identical"
)]
fn build_service_spec(
    platform: Platform,
    bin_dir: &HostPath,
    unit_dir: &HostPath,
    state_dir: &HostPath,
    unit_name: &str,
    label: &str,
    with_slice: bool,
    windows_mode: WindowsServiceMode,
) -> Result<ServiceSpec, CliError> {
    let program = join_host(bin_dir, &exe_name(platform, "opensecond-server"))?;
    let stdout_log = join_host(state_dir, "logs/stdout.log")?;
    let stderr_log = join_host(state_dir, "logs/stderr.log")?;
    let slice = with_slice.then(|| SliceSpec {
        name: SLICE_NAME.to_owned(),
        description: "OpenSecond resource slice".to_owned(),
        memory_max: Some("2G".to_owned()),
        cpu_quota: Some("200%".to_owned()),
    });

    Ok(ServiceSpec {
        unit_name: unit_name.to_owned(),
        label: label.to_owned(),
        description: "OpenSecond root supervisor daemon".to_owned(),
        program,
        args: vec!["serve".to_owned()],
        working_dir: Some(state_dir.clone()),
        env: BTreeMap::from([("OPENSECOND_LOG".to_owned(), "info".to_owned())]),
        restart: RestartPolicy::OnFailure,
        restart_delay_secs: 5,
        stdout_log: Some(stdout_log),
        stderr_log: Some(stderr_log),
        unit_dir: unit_dir.clone(),
        slice,
        windows_mode,
    })
}

fn build_cli_shims(
    layout: &HostLayout,
    cli_target: &HostPath,
) -> Result<Vec<CliShimSpec>, CliError> {
    let Some(shim_dir) = &layout.shim_dir else {
        return Ok(Vec::new());
    };
    let link_path = join_host(shim_dir, &exe_name(layout.platform, "opensecond"))?;
    if link_path == *cli_target
        || link_path.starts_with_dir(&layout.data_dir)
        || link_path.starts_with_dir(&layout.config_dir)
    {
        return Ok(Vec::new());
    }
    Ok(vec![CliShimSpec {
        link_path,
        target: cli_target.clone(),
    }])
}

fn build_native_messaging_specs(
    req: &AppSpecRequest,
    cli_target: &HostPath,
) -> Result<Vec<NativeMessagingSpec>, CliError> {
    let has_origins = !req.native_messaging_origins.is_empty();
    let has_firefox_ids = !req.native_messaging_firefox_ids.is_empty();
    let has_browsers = !req.native_messaging_browsers.is_empty();
    if !has_origins && !has_firefox_ids && !has_browsers {
        return Ok(Vec::new());
    }

    let browsers = select_browsers(&req.native_messaging_browsers, has_origins, has_firefox_ids)?;
    if browsers.is_empty() {
        return Ok(Vec::new());
    }

    let home = req.layout.browser_home.as_ref().ok_or_else(|| {
        CliError::failed("cannot resolve home directory for browser Native Messaging manifests")
            .with_fix("Set HOME (or USERPROFILE on Windows).")
    })?;

    let mut targets = Vec::with_capacity(browsers.len());
    for browser in browsers {
        let manifest_dir =
            native_messaging::default_manifest_dir(req.layout.platform, browser, home)
                .map_err(|err| CliError::failed(format!("invalid browser manifest path: {err}")))?;
        targets.push(BrowserTarget {
            browser,
            manifest_dir,
        });
    }

    Ok(vec![NativeMessagingSpec {
        host_name: NATIVE_MESSAGING_HOST_NAME.to_owned(),
        description: "OpenSecond browser Native Messaging host".to_owned(),
        executable: cli_target.clone(),
        browsers: targets,
        allowed_origins: req.native_messaging_origins.clone(),
        allowed_extensions: req.native_messaging_firefox_ids.clone(),
    }])
}

fn select_browsers(
    explicit: &[Browser],
    has_origins: bool,
    has_firefox_ids: bool,
) -> Result<Vec<Browser>, CliError> {
    if !explicit.is_empty() {
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(explicit.len());
        for &browser in explicit {
            if browser.is_chromium_family() && !has_origins {
                return Err(CliError::usage(format!(
                    "browser `{browser}` requires at least one `--native-messaging-origin`"
                )));
            }
            if browser.is_firefox() && !has_firefox_ids {
                return Err(CliError::usage(
                    "browser `firefox` requires at least one `--native-messaging-firefox-id`",
                ));
            }
            if seen.insert(browser) {
                out.push(browser);
            }
        }
        return Ok(out);
    }

    let mut out = Vec::new();
    if has_origins {
        out.extend([
            Browser::Chrome,
            Browser::Chromium,
            Browser::Brave,
            Browser::Edge,
        ]);
    }
    if has_firefox_ids {
        out.push(Browser::Firefox);
    }
    Ok(out)
}

fn build_legacy_units(
    platform: Platform,
    unit_dir: &HostPath,
    retire_units: &[String],
) -> Result<Vec<LegacyUnitSpec>, CliError> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(retire_units.len());
    for raw in retire_units {
        let key = raw.strip_suffix(".service").unwrap_or(raw).to_owned();
        if !seen.insert(key) {
            continue;
        }
        let unit_path = match platform {
            Platform::Linux => systemd::service_unit_path(unit_dir, raw),
            Platform::MacOs => launchd::plist_path(unit_dir, raw),
            Platform::Windows => {
                let stem = raw.strip_suffix(".service").unwrap_or(raw);
                unit_dir.join(&format!("{stem}.xml"))
            }
        }
        .map_err(|err| CliError::usage(format!("invalid `--retire-unit` `{raw}`: {err}")))?;
        out.push(LegacyUnitSpec {
            name: raw.clone(),
            unit_path: Some(unit_path),
        });
    }
    Ok(out)
}

fn spec_from_receipt(receipt: &InstallReceipt) -> Result<AppSpec, CliError> {
    let mut executables = Vec::new();
    let mut cli_shims = Vec::new();

    for entry in &receipt.entries {
        match (&entry.kind, &entry.target) {
            (ManagedEntryKind::Binary, ManagedTarget::File { sha256, mode }) => {
                let name = entry
                    .path
                    .file_name()
                    .ok_or_else(|| CliError::failed("receipt binary path has no filename"))?
                    .to_owned();
                executables.push(ManagedExecutable {
                    name,
                    content: FileContent::CopyFrom {
                        source: entry.path.clone(),
                        sha256: *sha256,
                    },
                    mode: *mode,
                });
            }
            (ManagedEntryKind::CliShim, ManagedTarget::Symlink { destination }) => {
                cli_shims.push(CliShimSpec {
                    link_path: entry.path.clone(),
                    target: destination.clone(),
                });
            }
            _ => {}
        }
    }

    let service = if let Some(svc) = receipt.services.first() {
        let unit_dir = svc
            .unit_path
            .parent()
            .ok_or_else(|| CliError::failed("receipt service unit path has no parent directory"))?;
        let windows_mode = if svc.unit_path.as_str().ends_with(".service.json") {
            WindowsServiceMode::WindowsService
        } else {
            WindowsServiceMode::TaskScheduler
        };
        Some(build_service_spec(
            receipt.platform,
            &receipt.bin_dir,
            &unit_dir,
            &receipt.state_dirs.state_dir,
            &svc.unit_name,
            &svc.label,
            svc.slice_name.is_some(),
            windows_mode,
        )?)
    } else {
        None
    };

    let spec = AppSpec {
        app_id: receipt.app_id.clone(),
        display_name: DISPLAY_NAME.to_owned(),
        version: receipt.app_version.clone(),
        platform: receipt.platform,
        receipt_path: receipt.receipt_path.clone(),
        binaries: BinaryPlane {
            bin_dir: receipt.bin_dir.clone(),
            executables,
        },
        hooks: HooksPlane {
            service,
            native_messaging: Vec::new(),
            cli_shims,
            url_schemes: Vec::new(),
            legacy_units: Vec::new(),
            legacy_paths: Vec::new(),
        },
        state: StatePlane {
            data_dir: receipt.state_dirs.data_dir.clone(),
            config_dir: receipt.state_dirs.config_dir.clone(),
            state_dir: receipt.state_dirs.state_dir.clone(),
            cache_dir: receipt.state_dirs.cache_dir.clone(),
            schema_version: receipt.state_schema_version,
        },
    };
    spec.validate()
        .map_err(|err| CliError::failed(format!("receipt describes invalid spec: {err}")))?;
    Ok(spec)
}

fn inspect_receipt_native_messaging(
    receipt: &InstallReceipt,
    host: &impl HostView,
    report: &mut DoctorReport,
) -> Result<(), CliError> {
    for nm in &receipt.native_messaging {
        if host.exists(&nm.manifest_path) {
            if let Some(actual) = host
                .file_hash(&nm.manifest_path)
                .map_err(|err| CliError::failed(err.to_string()))?
                && actual != nm.sha256
            {
                report.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    kind: DiagnosticKind::DriftedFile {
                        path: nm.manifest_path.clone(),
                        expected: nm.sha256,
                        actual,
                    },
                    message: format!(
                        "native messaging manifest `{}` drifted from receipt digest",
                        nm.manifest_path
                    ),
                });
            }
            if let Some(actual_mode) = host
                .file_mode(&nm.manifest_path)
                .map_err(|err| CliError::failed(err.to_string()))?
                && actual_mode != FileMode::Regular
            {
                report.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    kind: DiagnosticKind::DriftedMode {
                        path: nm.manifest_path.clone(),
                        expected: FileMode::Regular,
                        actual: actual_mode,
                    },
                    message: format!(
                        "native messaging manifest `{}` mode {actual_mode} differs from {}",
                        nm.manifest_path,
                        FileMode::Regular
                    ),
                });
            }
        } else {
            report.diagnostics.push(Diagnostic {
                severity: Severity::Error,
                kind: DiagnosticKind::MissingFile {
                    path: nm.manifest_path.clone(),
                    plane: opensecond_install::Plane::Hooks,
                    entry_kind: ManagedEntryKind::NativeMessagingManifest,
                },
                message: format!(
                    "native messaging manifest missing at `{}`",
                    nm.manifest_path
                ),
            });
        }
        if !host.native_messaging_registered(nm.browser, &nm.host_name) {
            report.diagnostics.push(Diagnostic {
                severity: Severity::Error,
                kind: DiagnosticKind::MissingNativeMessaging {
                    browser: nm.browser,
                    host_name: nm.host_name.clone(),
                    manifest_path: nm.manifest_path.clone(),
                },
                message: format!(
                    "native messaging host `{}` is not registered for {}",
                    nm.host_name, nm.browser
                ),
            });
        }
    }
    Ok(())
}

fn resolve_from_app_id(from_dir: &HostPath, explicit: Option<&str>) -> Result<AppId, CliError> {
    if let Some(raw) = explicit {
        return AppId::new(raw)
            .map_err(|err| CliError::usage(format!("invalid `--from-app-id` `{raw}`: {err}")));
    }
    let candidate = from_dir.file_name().unwrap_or("legacy");
    let sanitized: String = candidate
        .chars()
        .map(|ch| {
            let low = ch.to_ascii_lowercase();
            if low.is_ascii_lowercase() || low.is_ascii_digit() || matches!(low, '.' | '_' | '-') {
                low
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = sanitized.trim_start_matches(|ch: char| !ch.is_ascii_alphanumeric());
    let token = if trimmed.is_empty() || trimmed == APP_ID {
        "legacy"
    } else {
        trimmed
    };
    let bounded: String = token.chars().take(AppId::MAX_LEN).collect();
    AppId::new(bounded)
        .or_else(|_| AppId::new("legacy"))
        .map_err(|err| CliError::failed(err.to_string()))
}

fn collect_migration_transfers(
    from_dir: &HostPath,
    state: &StatePlane,
    host: &impl HostView,
) -> Result<Vec<DataTransfer>, CliError> {
    let sub_data = join_host(from_dir, "data")?;
    let sub_config = join_host(from_dir, "config")?;
    let has_data = host.is_dir(&sub_data);
    let has_config = host.is_dir(&sub_config);

    if !has_data && !has_config {
        return Ok(vec![DataTransfer {
            source: from_dir.clone(),
            destination: state.data_dir.clone(),
            kind: TransferKind::Directory,
            required: true,
        }]);
    }

    let mut transfers = Vec::new();
    if has_data {
        transfers.push(DataTransfer {
            source: sub_data,
            destination: state.data_dir.clone(),
            kind: TransferKind::Directory,
            required: false,
        });
    }
    if has_config {
        transfers.push(DataTransfer {
            source: sub_config,
            destination: state.config_dir.clone(),
            kind: TransferKind::Directory,
            required: false,
        });
    }

    let children = host
        .list_dir(from_dir)
        .map_err(|err| CliError::failed(format!("cannot list `{from_dir}`: {err}")))?;
    for child in children {
        let Some(name) = child.file_name() else {
            continue;
        };
        if name == "data" || name == "config" {
            continue;
        }
        let kind = if host.is_dir(&child) {
            TransferKind::Directory
        } else {
            TransferKind::File
        };
        let destination = join_host(&state.data_dir, name)?;
        transfers.push(DataTransfer {
            source: child,
            destination,
            kind,
            required: false,
        });
    }
    Ok(transfers)
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
}

fn env_or_home(
    preferred: Option<&Path>,
    home: Option<&Path>,
    rel_under_home: &str,
) -> Result<HostPath, CliError> {
    if let Some(dir) = preferred {
        return resolve_host_path(dir);
    }
    let home_host = require_home(home)?;
    join_host(&home_host, rel_under_home)
}

fn require_home(home: Option<&Path>) -> Result<HostPath, CliError> {
    let raw = home.ok_or_else(|| {
        CliError::failed("This computer has no HOME directory.")
            .with_fix("Set HOME or pass explicit directory flags.")
    })?;
    resolve_host_path(raw)
}

fn resolve_override(
    override_path: Option<&Path>,
    fallback: impl FnOnce() -> Result<HostPath, CliError>,
) -> Result<HostPath, CliError> {
    match override_path {
        Some(path) => resolve_host_path(path),
        None => fallback(),
    }
}

fn resolve_shim_dir(
    overrides: &LayoutOverrides,
    fallback: impl FnOnce() -> Result<HostPath, CliError>,
) -> Result<Option<HostPath>, CliError> {
    if overrides.no_shim {
        return Ok(None);
    }
    resolve_override(overrides.shim_dir.as_deref(), fallback).map(Some)
}

fn join_host(base: &HostPath, rel: &str) -> Result<HostPath, CliError> {
    base.join(rel).map_err(|err| {
        CliError::usage(format!(
            "invalid path segment `{rel}` under `{base}`: {err}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use opensecond_install::{
        FakeHost, MigrationOutcome, ServiceStatus, UninstallMode, apply_plan, doctor,
        execute_migration, plan_uninstall_from_path, reconcile,
    };

    use super::*;

    fn linux_env() -> HostEnv {
        HostEnv {
            home: Some(PathBuf::from("/srv/user")),
            ..HostEnv::default()
        }
    }

    fn sample_request(layout: HostLayout) -> AppSpecRequest {
        AppSpecRequest {
            version: "0.1.0".to_owned(),
            layout,
            cli_content: FileContent::inline(b"#!/bin/sh\necho opensecond\n"),
            server_content: Some(FileContent::inline(b"#!/bin/sh\necho opensecond-server\n")),
            include_service: true,
            native_messaging_origins: vec![
                "chrome-extension://knldjmfmopnpolahpmmgbagdohdnhkik/".to_owned(),
            ],
            native_messaging_firefox_ids: vec!["addon@example.org".to_owned()],
            native_messaging_browsers: vec![
                Browser::Chrome,
                Browser::Chromium,
                Browser::Brave,
                Browser::Edge,
                Browser::Firefox,
            ],
            retire_units: vec!["legacy-daemon.service".to_owned()],
        }
    }

    #[test]
    fn resolves_clean_three_plane_layouts_across_platforms() {
        let linux = HostLayout::resolve(Platform::Linux, &linux_env(), &LayoutOverrides::default())
            .unwrap();
        assert_eq!(
            linux.bin_dir.as_str(),
            "/srv/user/.local/share/opensecond/bin"
        );
        assert_eq!(
            linux.data_dir.as_str(),
            "/srv/user/.local/share/opensecond/data"
        );
        assert_eq!(linux.config_dir.as_str(), "/srv/user/.config/opensecond");
        assert_eq!(
            linux.state_dir.as_str(),
            "/srv/user/.local/state/opensecond"
        );
        assert_eq!(linux.cache_dir.as_str(), "/srv/user/.cache/opensecond");
        assert_eq!(linux.unit_dir.as_str(), "/srv/user/.config/systemd/user");
        assert_eq!(
            linux.shim_dir.as_ref().map(HostPath::as_str),
            Some("/srv/user/.local/bin")
        );

        let mac_env = HostEnv {
            home: Some(PathBuf::from("/srv/user")),
            ..HostEnv::default()
        };
        let macos =
            HostLayout::resolve(Platform::MacOs, &mac_env, &LayoutOverrides::default()).unwrap();
        assert_eq!(
            macos.bin_dir.as_str(),
            "/srv/user/Library/Application Support/OpenSecond/bin"
        );
        assert_eq!(macos.unit_dir.as_str(), "/srv/user/Library/LaunchAgents");
        assert_eq!(
            macos.cache_dir.as_str(),
            "/srv/user/Library/Caches/OpenSecond"
        );

        let win_env = HostEnv {
            user_profile: Some(PathBuf::from(r"C:\AppData\Example")),
            local_app_data: Some(PathBuf::from(r"C:\AppData\Example\Local")),
            app_data: Some(PathBuf::from(r"C:\AppData\Example\Roaming")),
            ..HostEnv::default()
        };
        let win =
            HostLayout::resolve(Platform::Windows, &win_env, &LayoutOverrides::default()).unwrap();
        assert_eq!(
            win.bin_dir.as_str(),
            r"C:\AppData\Example\Local\OpenSecond\bin"
        );
        assert_eq!(
            win.data_dir.as_str(),
            r"C:\AppData\Example\Roaming\OpenSecond\data"
        );
        assert_eq!(
            win.unit_dir.as_str(),
            r"C:\AppData\Example\Local\OpenSecond\units"
        );
        assert!(win.shim_dir.is_none());

        for layout in [linux, macos, win] {
            let spec = build_app_spec(&sample_request(layout)).unwrap();
            assert!(spec.validate().is_ok());
            assert_eq!(spec.hooks.service.as_ref().unwrap().unit_name, "opensecond");
            assert_eq!(spec.hooks.native_messaging[0].browsers.len(), 5);
        }
    }

    #[test]
    fn explicit_overrides_work_without_home_env() {
        let overrides = LayoutOverrides {
            bin_dir: Some(PathBuf::from("/srv/custom/bin")),
            data_dir: Some(PathBuf::from("/srv/custom/data")),
            config_dir: Some(PathBuf::from("/srv/custom/config")),
            state_dir: Some(PathBuf::from("/srv/custom/state")),
            cache_dir: Some(PathBuf::from("/srv/custom/cache")),
            unit_dir: Some(PathBuf::from("/srv/custom/units")),
            shim_dir: None,
            no_shim: true,
        };
        let layout = HostLayout::resolve(Platform::Linux, &HostEnv::default(), &overrides).unwrap();
        assert_eq!(layout.bin_dir.as_str(), "/srv/custom/bin");
        assert!(layout.shim_dir.is_none());
    }

    #[test]
    fn browser_allowlist_mismatch_is_rejected() {
        let layout =
            HostLayout::resolve(Platform::Linux, &linux_env(), &LayoutOverrides::default())
                .unwrap();
        let mut req = sample_request(layout);
        req.native_messaging_origins.clear();
        let err = build_app_spec(&req).unwrap_err();
        assert_eq!(err.exit(), Exit::Usage);
    }

    #[test]
    fn fake_host_install_idempotence_drift_and_uninstall() {
        let layout =
            HostLayout::resolve(Platform::Linux, &linux_env(), &LayoutOverrides::default())
                .unwrap();
        let spec = build_app_spec(&sample_request(layout)).unwrap();

        let mut host = FakeHost::new();
        let secret_path = spec.state.data_dir.join("identity.key").unwrap();
        host.seed_file(
            secret_path.clone(),
            b"test-secret-material",
            FileMode::Private,
        );
        host.seed_service("legacy-daemon.service", None, true, ServiceStatus::Running);

        let first = reconcile(&spec, &host, 1_800_000_000).unwrap();
        assert!(!first.is_empty());
        apply_plan(&mut host, &first.actions).unwrap();

        // Legacy unit retired and active supervisor running.
        assert_eq!(
            host.service_status("legacy-daemon.service"),
            ServiceStatus::NotInstalled
        );
        assert!(doctor(&spec, &host).unwrap().is_clean());
        assert!(diagnose_host(&spec.receipt_path, &host).unwrap().is_clean());

        // Second reconcile is idempotent (zero actions).
        let second = reconcile(&spec, &host, 1_800_000_500).unwrap();
        assert!(second.is_empty());

        // Drift detection on binary and native messaging manifest.
        let bin_path = spec.binaries.bin_dir.join("opensecond").unwrap();
        host.seed_file(bin_path, b"tampered", FileMode::Regular);
        let nm_path = spec.hooks.native_messaging[0].browsers[0]
            .manifest_dir
            .join("dev.opensecond.host.json")
            .unwrap();
        host.seed_file(nm_path, b"{\"broken\":true}\n", FileMode::Regular);

        let drifted = diagnose_host(&spec.receipt_path, &host).unwrap();
        assert!(!drifted.is_healthy());
        assert!(drifted.diagnostics.len() >= 2);

        // Reconcile heals drift.
        let heal = reconcile(&spec, &host, 1_800_000_600).unwrap();
        apply_plan(&mut host, &heal.actions).unwrap();
        assert!(diagnose_host(&spec.receipt_path, &host).unwrap().is_clean());

        // Default uninstall keeps Plane 3 user data and secrets intact.
        let keep =
            plan_uninstall_from_path(&spec.receipt_path, &host, UninstallMode::KeepData).unwrap();
        apply_plan(&mut host, &keep.actions).unwrap();
        assert!(!host.exists(&spec.receipt_path));
        assert!(!host.exists(&spec.binaries.bin_dir.join("opensecond").unwrap()));
        assert_eq!(
            host.read_file(&secret_path).unwrap().as_deref(),
            Some(b"test-secret-material".as_slice())
        );

        // Re-install and purge removes Plane 3 too.
        let reinstall = reconcile(&spec, &host, 1_800_000_700).unwrap();
        apply_plan(&mut host, &reinstall.actions).unwrap();
        let purge =
            plan_uninstall_from_path(&spec.receipt_path, &host, UninstallMode::PurgeAll).unwrap();
        apply_plan(&mut host, &purge.actions).unwrap();
        assert!(!host.exists(&spec.state.data_dir));
    }

    #[test]
    fn fake_host_migration_rollback_and_idempotence() {
        let layout =
            HostLayout::resolve(Platform::Linux, &linux_env(), &LayoutOverrides::default())
                .unwrap();
        let spec = build_app_spec(&sample_request(layout)).unwrap();

        let mut host = FakeHost::new();
        let legacy_root = HostPath::new("/srv/user/.local/share/legacy-app").unwrap();
        let legacy_secret = legacy_root.join("data/identity.key").unwrap();
        let legacy_cfg = legacy_root.join("config/settings.json").unwrap();
        let legacy_extra = legacy_root.join("notes.txt").unwrap();
        host.seed_file(
            legacy_secret.clone(),
            b"example-key-material",
            FileMode::Private,
        );
        host.seed_file(legacy_cfg, b"{}", FileMode::Private);
        host.seed_file(legacy_extra, b"extra", FileMode::Regular);
        host.seed_service("legacy-daemon.service", None, true, ServiceStatus::Running);

        let migration = build_migration_spec(
            &MigrationRequest {
                from_dir: legacy_root,
                from_app_id: None,
                migration_id: None,
                snapshot_dir: None,
                to_spec: spec.clone(),
            },
            &host,
        )
        .unwrap();
        assert_eq!(migration.from_app_id.as_str(), "legacy-app");

        // Simulated health-check failure rolls back cleanly without losing legacy data or service.
        host.set_health_check_failure("opensecond", "simulated startup error");
        let rolled_back = execute_migration(&migration, &mut host, 1_800_001_000).unwrap();
        assert!(matches!(rolled_back, MigrationOutcome::RolledBack { .. }));
        assert_eq!(
            host.read_file(&legacy_secret).unwrap().as_deref(),
            Some(b"example-key-material".as_slice())
        );
        assert_eq!(
            host.service_status("legacy-daemon.service"),
            ServiceStatus::Running
        );
        assert!(!host.exists(&spec.receipt_path));

        // Clear failure and run migration to completion; repeat run is idempotent.
        host.clear_health_check_failure("opensecond");
        let completed = execute_migration(&migration, &mut host, 1_800_001_100).unwrap();
        assert!(matches!(completed, MigrationOutcome::Completed { .. }));
        assert_eq!(
            host.read_file(&spec.state.data_dir.join("identity.key").unwrap())
                .unwrap()
                .as_deref(),
            Some(b"example-key-material".as_slice())
        );
        assert_eq!(
            host.read_file(&spec.state.config_dir.join("settings.json").unwrap())
                .unwrap()
                .as_deref(),
            Some(b"{}".as_slice())
        );
        assert_eq!(
            host.read_file(&spec.state.data_dir.join("notes.txt").unwrap())
                .unwrap()
                .as_deref(),
            Some(b"extra".as_slice())
        );

        let repeat = execute_migration(&migration, &mut host, 1_800_001_200).unwrap();
        assert_eq!(repeat, MigrationOutcome::AlreadyCompleted);
    }
}
