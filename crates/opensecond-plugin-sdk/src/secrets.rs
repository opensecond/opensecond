//! File-backed secrets directory shared by the server and built-in plugins: each secret is stored
//! as a file named for what it holds (lowercase ASCII letters, digits, and dashes) and read fresh
//! on every access so updates take effect immediately.

use std::fs;
use std::io::{self, Write as _};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

/// File-backed secrets directory.
#[derive(Clone, Debug)]
pub struct Secrets {
    dir: PathBuf,
}

impl Secrets {
    /// Opens the secrets directory at `dir`.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Directory path.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Reads secret `name` trimmed; empty when absent, invalid, or unreadable.
    pub fn read(&self, name: &str) -> std::future::Ready<String> {
        if !is_name(name) {
            return std::future::ready(String::new());
        }
        std::future::ready(
            fs::read_to_string(self.dir.join(name))
                .map_or_else(|_| String::new(), |value| value.trim().to_owned()),
        )
    }

    /// Writes `value` as secret `name`, creating the directory if missing with owner-only
    /// permissions on Unix.
    ///
    /// # Errors
    ///
    /// The I/O error, or [`io::ErrorKind::InvalidInput`] for an invalid secret name.
    pub fn write(&self, name: &str, value: &str) -> std::future::Ready<io::Result<()>> {
        std::future::ready(self.write_sync(name, value))
    }

    fn write_sync(&self, name: &str, value: &str) -> io::Result<()> {
        if !is_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a secret's name",
            ));
        }
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&self.dir)?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(self.dir.join(name))?;
        file.write_all(value.as_bytes())?;
        file.sync_all()
    }

    /// Removes secret `name`, returning whether it existed.
    ///
    /// # Errors
    ///
    /// The I/O error, other than [`io::ErrorKind::NotFound`].
    pub fn remove(&self, name: &str) -> std::future::Ready<io::Result<bool>> {
        if !is_name(name) {
            return std::future::ready(Ok(false));
        }
        std::future::ready(match fs::remove_file(self.dir.join(name)) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        })
    }

    /// Sorted names of all entries in the secrets directory.
    pub fn names(&self) -> std::future::Ready<Vec<String>> {
        let mut names = Vec::new();
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return std::future::ready(names);
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                names.push(name.to_owned());
            }
        }
        names.sort();
        std::future::ready(names)
    }
}

/// Whether `name` is a valid secret file name: lowercase ASCII letters, digits, and dashes.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

    #[tokio::test]
    async fn secrets_are_written_read_listed_and_removed() {
        let id = NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "opensecond-sdk-secrets-{}-{id}",
            std::process::id()
        ));
        if root.exists() {
            fs::remove_dir_all(&root).unwrap();
        }
        let secrets = Secrets::new(root.join("secrets"));
        assert_eq!(secrets.read("slack-acme-user").await, "");
        assert_eq!(secrets.names().await.len(), 0);
        secrets
            .write("slack-acme-user", " xoxp-1 \n")
            .await
            .unwrap();
        assert_eq!(secrets.read("slack-acme-user").await, "xoxp-1");
        assert_eq!(secrets.names().await, ["slack-acme-user"]);
        assert!(secrets.write("../out", "x").await.is_err());
        assert_eq!(secrets.read("../out").await, "");
        assert!(secrets.remove("slack-acme-user").await.unwrap());
        assert!(!secrets.remove("slack-acme-user").await.unwrap());
        fs::remove_dir_all(&root).unwrap();
    }
}
