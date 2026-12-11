//! The CLI's own folder and its settings file: the server this computer signed in to, the
//! machine its pairing link named, and where its session is kept.
//!
//! The folder is `OPENSECOND_CONFIG_DIR` when set; else `~/Library/Application Support/OpenSecond/CLI`
//! on macOS, `%APPDATA%\OpenSecond\CLI` on Windows, and `$XDG_CONFIG_HOME/opensecond`
//! (`~/.config/opensecond`) elsewhere. It is made owner-only (0700), and every file in it 0600.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::exit::CliError;

/// The variable that names the CLI's folder (tests, or a second sign-in on one computer).
pub(crate) const CONFIG_DIR_VAR: &str = "OPENSECOND_CONFIG_DIR";

/// The settings file's name.
const CONFIG_FILE: &str = "config.json";

/// The CLI's folder.
#[derive(Debug, Clone)]
pub(crate) struct Dirs {
    root: PathBuf,
}

impl Dirs {
    /// The folder at `root`.
    pub(crate) fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder the environment names, or the platform's place for it.
    pub(crate) fn from_env() -> Result<Self, CliError> {
        if let Some(dir) = std::env::var_os(CONFIG_DIR_VAR).filter(|dir| !dir.is_empty()) {
            return Ok(Self::at(dir));
        }
        let home = || {
            std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .map(PathBuf::from)
        };
        let place = |app: &str, xdg: &str| {
            if cfg!(target_os = "macos") {
                home().map(|home| {
                    home.join("Library/Application Support")
                        .join(app)
                        .join("CLI")
                })
            } else if cfg!(windows) {
                std::env::var_os("APPDATA")
                    .filter(|dir| !dir.is_empty())
                    .map(|dir| PathBuf::from(dir).join(app).join("CLI"))
            } else {
                std::env::var_os("XDG_CONFIG_HOME")
                    .filter(|dir| !dir.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| home().map(|home| home.join(".config")))
                    .map(|dir| dir.join(xdg))
            }
        };
        let root = place("OpenSecond", "opensecond")
            .map(|current| keep_legacy(current, place("Emberhut", "emberhut")));
        root.map(Self::at).ok_or_else(|| {
            CliError::failed("This computer has no home folder to keep the CLI's settings in.")
                .with_fix(format!("Set {CONFIG_DIR_VAR} to a folder for them."))
        })
    }

    /// The folder (for the Unix tests of its mode).
    #[cfg(all(test, unix))]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The settings file.
    pub(crate) fn config_file(&self) -> PathBuf {
        self.root.join(CONFIG_FILE)
    }

    /// The file a session for `server` is kept in, when it isn't in the keychain.
    pub(crate) fn session_file(&self, server: &str) -> PathBuf {
        self.root
            .join("sessions")
            .join(format!("{}.json", file_name(server)))
    }

    /// The chat's line history.
    pub(crate) fn history_file(&self) -> PathBuf {
        self.root.join("chat-history.txt")
    }

    /// Makes the folder (and `sessions/`), owner-only.
    pub(crate) fn make(&self) -> Result<(), CliError> {
        for dir in [self.root.clone(), self.root.join("sessions")] {
            fs::create_dir_all(&dir).map_err(|error| io_error(&dir, &error))?;
            owner_only(&dir, 0o700)?;
        }
        Ok(())
    }

    /// The settings, or the defaults when there is no file yet.
    pub(crate) fn load(&self) -> Result<Config, CliError> {
        let path = self.config_file();
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                CliError::failed(format!("{} isn't a settings file: {error}", path.display()))
                    .with_fix("Move it away and run `opensecond login` again.")
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(io_error(&path, &error)),
        }
    }

    /// Saves the settings, atomically and 0600.
    pub(crate) fn save(&self, config: &Config) -> Result<(), CliError> {
        self.make()?;
        let path = self.config_file();
        let bytes = serde_json::to_vec_pretty(config)
            .map_err(|error| CliError::failed(format!("couldn't write the settings: {error}")))?;
        write_private(&path, &bytes)
    }
}

/// The CLI's folder: `current`, unless only the folder from before the rename (Emberhut is now
/// OpenSecond) is there, which then stays in use where it is, settings and sessions together.
fn keep_legacy(current: PathBuf, legacy: Option<PathBuf>) -> PathBuf {
    match legacy {
        Some(legacy) if !current.exists() && legacy.is_dir() => legacy,
        _ => current,
    }
}

/// What the CLI keeps between runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Config {
    /// The server this computer signed in to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) server: Option<String>,
    /// The machine the pairing link named, when it was paired with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) machine: Option<String>,
    /// Where the session is kept.
    #[serde(default)]
    pub(crate) credentials: Kept,
}

/// Where a session is kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kept {
    /// The OS keychain.
    Keychain,
    /// A 0600 file in the CLI's folder.
    #[default]
    File,
}

impl Kept {
    /// Its name, in words.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Keychain => "the keychain",
            Self::File => "a private file",
        }
    }
}

/// A server address as a file name: letters and digits kept, everything else `_`.
fn file_name(server: &str) -> String {
    server
        .trim_end_matches('/')
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Writes `bytes` to `path` through a temporary file beside it, 0600 from the start.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    let temporary = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| io_error(&temporary, &error))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| io_error(&temporary, &error))?;
    drop(file);
    owner_only(&temporary, 0o600)?;
    fs::rename(&temporary, path).map_err(|error| io_error(path, &error))
}

/// Makes `path` owner-only: `mode` (0700 for a folder, 0600 for a file).
#[cfg(unix)]
pub(crate) fn owner_only(path: &Path, mode: u32) -> Result<(), CliError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|error| io_error(path, &error))
}

/// Nothing to do on Windows: the folder is in the user's profile, which only they can open.
#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the same signature as the Unix one, which can fail"
)]
pub(crate) fn owner_only(_path: &Path, _mode: u32) -> Result<(), CliError> {
    Ok(())
}

/// A file that couldn't be read or written.
fn io_error(path: &Path, error: &std::io::Error) -> CliError {
    CliError::failed(format!("couldn't use {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_from_before_the_rename_stays_in_use_until_a_new_one_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("opensecond");
        let legacy = dir.path().join("emberhut");
        assert_eq!(keep_legacy(current.clone(), Some(legacy.clone())), current);
        fs::create_dir(&legacy).unwrap();
        assert_eq!(keep_legacy(current.clone(), Some(legacy.clone())), legacy);
        assert_eq!(keep_legacy(current.clone(), None), current);
        fs::create_dir(&current).unwrap();
        assert_eq!(keep_legacy(current.clone(), Some(legacy)), current);
    }

    #[test]
    fn settings_save_and_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::at(dir.path().join("cli"));
        assert_eq!(dirs.load().unwrap(), Config::default());
        let config = Config {
            server: Some("https://hut.example.com".to_owned()),
            machine: None,
            credentials: Kept::Keychain,
        };
        dirs.save(&config).unwrap();
        assert_eq!(dirs.load().unwrap(), config);
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_and_its_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::at(dir.path().join("cli"));
        dirs.save(&Config::default()).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dirs.root()), 0o700);
        assert_eq!(mode(&dirs.root().join("sessions")), 0o700);
        assert_eq!(mode(&dirs.config_file()), 0o600);
    }

    #[test]
    fn each_server_has_its_own_session_file() {
        let dirs = Dirs::at("/c");
        assert_ne!(
            dirs.session_file("https://a.example.com"),
            dirs.session_file("https://b.example.com")
        );
        assert_eq!(
            dirs.session_file("http://127.0.0.1:18990/"),
            dirs.session_file("http://127.0.0.1:18990")
        );
    }
}
