//! Where this computer's session is kept: the OS keychain where there is one that answers (the
//! macOS Keychain, the Windows Credential Manager, the Secret Service on Linux), else a 0600 file
//! in the CLI's folder.
//!
//! The keychain item holds the session as the client's session file would (its install id, its
//! tokens and its device), one item per server. A session of a newer client's format is neither
//! read nor overwritten, as the file store does.

use std::fmt;
use std::sync::Arc;

use opensecond_client::{
    FileSessionStore, MemorySessionStore, Session, SessionStore, StoreError, stored_version,
};

use crate::config::{Dirs, Kept};

/// The keychain service every item of this CLI is kept under.
pub(crate) const SERVICE: &str = "ai.opensecond.cli";

/// The service the CLI kept its items under before the rename (Emberhut is now OpenSecond): a
/// session there is read when there is none under [`SERVICE`], so this computer stays signed in.
pub(crate) const LEGACY_SERVICE: &str = "com.emberhut.cli";

/// One secret in a keychain: the session for one server.
pub(crate) trait Item: Send + Sync {
    /// Its bytes; `None` when there is no item.
    fn read(&self) -> Result<Option<Vec<u8>>, StoreError>;
    /// Makes `bytes` its own.
    fn write(&self, bytes: &[u8]) -> Result<(), StoreError>;
    /// Removes it; none is fine.
    fn delete(&self) -> Result<(), StoreError>;
}

/// Opens the item for a server; `None` where there is no keychain.
type OpenItem = dyn Fn(&str) -> Option<Box<dyn Item>> + Send + Sync;

/// A keychain: where items for servers are made.
#[derive(Clone)]
pub(crate) struct Keychain {
    open: Arc<OpenItem>,
}

impl fmt::Debug for Keychain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keychain").finish_non_exhaustive()
    }
}

impl Keychain {
    /// The keychain `open` makes items in (`None`: there is none here).
    pub(crate) fn new(
        open: impl Fn(&str) -> Option<Box<dyn Item>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            open: Arc::new(open),
        }
    }

    /// This computer's keychain, if it has one, with the items from before the rename read
    /// through ([`WithLegacy`]).
    pub(crate) fn system() -> Self {
        Self::new(|server| {
            let current = system::item(SERVICE, server)?;
            Some(match system::item(LEGACY_SERVICE, server) {
                Some(legacy) => Box::new(WithLegacy { current, legacy }) as Box<dyn Item>,
                None => current,
            })
        })
    }

    /// No keychain at all.
    #[cfg(test)]
    pub(crate) fn none() -> Self {
        Self::new(|_| None)
    }

    /// The item for `server`, when there is a keychain.
    fn item(&self, server: &str) -> Option<Box<dyn Item>> {
        (self.open)(server)
    }

    /// Whether the keychain answers here: an item can be read (or isn't there). A keychain
    /// that is locked or out of reach (over SSH, with no desktop session) doesn't.
    pub(crate) fn answers(&self, server: &str) -> bool {
        self.item(server).is_some_and(|item| item.read().is_ok())
    }
}

/// The session store for `server`, kept as `kept` says.
pub(crate) fn store(dirs: &Dirs, keychain: &Keychain, server: &str, kept: Kept) -> CliStore {
    let file = FileSessionStore::new(dirs.session_file(server));
    match (kept, keychain.item(server)) {
        (Kept::Keychain, Some(item)) => CliStore::Keychain(KeychainStore { item }),
        _ => CliStore::File(file),
    }
}

/// A session kept in the keychain or a file.
#[derive(Debug)]
pub(crate) enum CliStore {
    /// In the keychain.
    Keychain(KeychainStore),
    /// In a 0600 file.
    File(FileSessionStore),
    /// Nowhere: for a look at a server this computer isn't signed in to.
    Memory(MemorySessionStore),
}

impl SessionStore for CliStore {
    fn load(&self) -> Result<Option<Session>, StoreError> {
        match self {
            Self::Keychain(store) => store.load(),
            Self::File(store) => store.load(),
            Self::Memory(store) => store.load(),
        }
    }

    fn save(&self, session: &Session) -> Result<(), StoreError> {
        match self {
            Self::Keychain(store) => store.save(session),
            Self::File(store) => store.save(session),
            Self::Memory(store) => store.save(session),
        }
    }

    fn clear(&self) -> Result<(), StoreError> {
        match self {
            Self::Keychain(store) => store.clear(),
            Self::File(store) => store.clear(),
            Self::Memory(store) => store.clear(),
        }
    }
}

/// A session in a keychain item.
pub(crate) struct KeychainStore {
    item: Box<dyn Item>,
}

impl fmt::Debug for KeychainStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeychainStore").finish_non_exhaustive()
    }
}

/// [`StoreError::NewerFormatInStore`] when `bytes` are a newer client's session.
fn refuse_newer(bytes: &[u8]) -> Result<(), StoreError> {
    match stored_version(bytes) {
        Some(version) if version > Session::FORMAT_VERSION => {
            Err(StoreError::NewerFormatInStore { version })
        }
        _ => Ok(()),
    }
}

impl SessionStore for KeychainStore {
    fn load(&self) -> Result<Option<Session>, StoreError> {
        let Some(bytes) = self.item.read()? else {
            return Ok(None);
        };
        refuse_newer(&bytes)?;
        match serde_json::from_slice(&bytes) {
            Ok(session) => Ok(Some(session)),
            // An item that isn't a session is replaced at the next save: this computer signs in
            // again.
            Err(_) => Ok(None),
        }
    }

    fn save(&self, session: &Session) -> Result<(), StoreError> {
        if let Some(bytes) = self.item.read()? {
            refuse_newer(&bytes)?;
        }
        let bytes = serde_json::to_vec(session).map_err(StoreError::Encode)?;
        self.item.write(&bytes)
    }

    fn clear(&self) -> Result<(), StoreError> {
        self.item.delete()
    }
}

/// An item under the current service that falls back to the same server's item from before the
/// rename: read from the old one while the new one is missing (the next save writes the new
/// one), and removed from both, so signing out signs out.
pub(crate) struct WithLegacy {
    current: Box<dyn Item>,
    legacy: Box<dyn Item>,
}

impl Item for WithLegacy {
    fn read(&self) -> Result<Option<Vec<u8>>, StoreError> {
        match self.current.read()? {
            Some(bytes) => Ok(Some(bytes)),
            // An old item that can't be read (locked, or its owner app asked and was refused)
            // is as good as none: this computer signs in again.
            None => Ok(self.legacy.read().ok().flatten()),
        }
    }

    fn write(&self, bytes: &[u8]) -> Result<(), StoreError> {
        self.current.write(bytes)
    }

    fn delete(&self) -> Result<(), StoreError> {
        self.current.delete()?;
        self.legacy.delete()
    }
}

/// A keychain error as the store's.
fn backend(error: keyring_core::Error) -> StoreError {
    StoreError::Backend(Box::new(error))
}

/// The platform's keychain, through `keyring-core` and the store each platform has.
mod system {
    use std::sync::Arc;

    use keyring_core::{CredentialStore, Entry, Error};
    use opensecond_client::StoreError;

    use super::{Item, backend};

    /// The item for `server` under `service` in this computer's keychain; `None` where there is
    /// none.
    pub(super) fn item(service: &str, server: &str) -> Option<Box<dyn Item>> {
        let store = platform_store()?;
        let entry = Entry::new_in_store(&store, service, server.trim_end_matches('/')).ok()?;
        Some(Box::new(SystemItem { entry }))
    }

    #[cfg(target_os = "macos")]
    fn platform_store() -> Option<Arc<CredentialStore>> {
        let store: Arc<CredentialStore> =
            apple_native_keyring_store::keychain::Store::new().ok()?;
        Some(store)
    }

    #[cfg(target_os = "windows")]
    fn platform_store() -> Option<Arc<CredentialStore>> {
        let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new().ok()?;
        Some(store)
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn platform_store() -> Option<Arc<CredentialStore>> {
        // No session bus (a server, SSH without a desktop): no Secret Service to ask, and
        // asking would only wait for a timeout.
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").filter(|bus| !bus.is_empty())?;
        let store: Arc<CredentialStore> = zbus_secret_service_keyring_store::Store::new().ok()?;
        Some(store)
    }

    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    fn platform_store() -> Option<Arc<CredentialStore>> {
        None
    }

    /// A keychain entry.
    struct SystemItem {
        entry: Entry,
    }

    impl Item for SystemItem {
        fn read(&self) -> Result<Option<Vec<u8>>, StoreError> {
            match self.entry.get_secret() {
                Ok(bytes) => Ok(Some(bytes)),
                Err(Error::NoEntry) => Ok(None),
                Err(error) => Err(backend(error)),
            }
        }

        fn write(&self, bytes: &[u8]) -> Result<(), StoreError> {
            self.entry.set_secret(bytes).map_err(backend)
        }

        fn delete(&self) -> Result<(), StoreError> {
            match self.entry.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(error) => Err(backend(error)),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    use super::*;

    /// A keychain in memory: every item made from it shares one map.
    #[derive(Clone, Default)]
    pub(crate) struct FakeKeychain {
        items: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    }

    struct FakeItem {
        items: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        key: String,
    }

    impl FakeKeychain {
        pub(crate) fn keychain(&self) -> Keychain {
            let items = Arc::clone(&self.items);
            Keychain::new(move |server| {
                Some(Box::new(FakeItem {
                    items: Arc::clone(&items),
                    key: server.to_owned(),
                }) as Box<dyn Item>)
            })
        }

        pub(crate) fn holds(&self, server: &str) -> bool {
            self.items
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(server)
        }
    }

    impl Item for FakeItem {
        fn read(&self) -> Result<Option<Vec<u8>>, StoreError> {
            Ok(self
                .items
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&self.key)
                .cloned())
        }

        fn write(&self, bytes: &[u8]) -> Result<(), StoreError> {
            self.items
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(self.key.clone(), bytes.to_vec());
            Ok(())
        }

        fn delete(&self) -> Result<(), StoreError> {
            self.items
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&self.key);
            Ok(())
        }
    }

    const SERVER: &str = "https://hut.example.com";

    #[test]
    fn a_session_in_the_keychain_saves_loads_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeKeychain::default();
        let store = store(
            &Dirs::at(dir.path()),
            &fake.keychain(),
            SERVER,
            Kept::Keychain,
        );
        assert!(matches!(store, CliStore::Keychain(_)));
        let session = Session::new_install().unwrap();
        store.save(&session).unwrap();
        assert!(fake.holds(SERVER));
        assert!(
            !Dirs::at(dir.path()).session_file(SERVER).exists(),
            "no file"
        );
        assert_eq!(store.load().unwrap(), Some(session));
        store.clear().unwrap();
        assert!(!fake.holds(SERVER));
    }

    #[test]
    fn without_a_keychain_the_session_goes_in_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::at(dir.path());
        dirs.make().unwrap();
        let store = store(&dirs, &Keychain::none(), SERVER, Kept::Keychain);
        assert!(matches!(store, CliStore::File(_)));
        store.save(&Session::new_install().unwrap()).unwrap();
        assert!(dirs.session_file(SERVER).exists());
    }

    #[test]
    fn a_newer_clients_session_in_the_keychain_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeKeychain::default();
        let keychain = fake.keychain();
        keychain
            .item(SERVER)
            .unwrap()
            .write(br#"{"version": 99, "install": "zr-1"}"#)
            .unwrap();
        let store = store(&Dirs::at(dir.path()), &keychain, SERVER, Kept::Keychain);
        assert!(matches!(
            store.load(),
            Err(StoreError::NewerFormatInStore { version: 99 })
        ));
        assert!(store.save(&Session::new_install().unwrap()).is_err());
    }

    #[test]
    fn a_session_kept_before_the_rename_is_read_until_the_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let (current, legacy) = (FakeKeychain::default(), FakeKeychain::default());
        let old_session = Session::new_install().unwrap();
        legacy
            .keychain()
            .item(SERVER)
            .unwrap()
            .write(&serde_json::to_vec(&old_session).unwrap())
            .unwrap();
        let both = {
            let (current, legacy) = (current.clone(), legacy.clone());
            Keychain::new(move |server| {
                Some(Box::new(WithLegacy {
                    current: current.keychain().item(server)?,
                    legacy: legacy.keychain().item(server)?,
                }) as Box<dyn Item>)
            })
        };
        let store = store(&Dirs::at(dir.path()), &both, SERVER, Kept::Keychain);
        assert_eq!(store.load().unwrap(), Some(old_session));
        assert!(!current.holds(SERVER), "reading doesn't write");

        let new_session = Session::new_install().unwrap();
        store.save(&new_session).unwrap();
        assert!(current.holds(SERVER) && legacy.holds(SERVER));
        assert_eq!(store.load().unwrap(), Some(new_session));

        store.clear().unwrap();
        assert!(
            !current.holds(SERVER) && !legacy.holds(SERVER),
            "signed out of both"
        );
        assert_eq!(store.load().unwrap(), None);
        assert_eq!(LEGACY_SERVICE, "com.emberhut.cli");
    }

    #[test]
    fn a_keychain_that_answers_is_told_from_none() {
        assert!(FakeKeychain::default().keychain().answers(SERVER));
        assert!(!Keychain::none().answers(SERVER));
    }
}
