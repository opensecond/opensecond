//! The fake Mac helper for route and assistant tests.
#![expect(
    clippy::unwrap_used,
    reason = "the fake helper's lock: a poisoned one fails the test that holds it"
)]

use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use opensecond_api::mac::ExtensionFolder;
use opensecond_plugin_hands::mac::{MacError, MacHealth, MacHelper};
use serde_json::Value;
use tokio::sync::Notify;

/// The helper of the tests: offline until it is given a health; it locks, or refuses with the
/// words it is given.
#[derive(Debug, Default)]
pub(crate) struct FakeMac {
    script: Mutex<Script>,
}

#[derive(Debug, Default)]
struct Script {
    health: Option<MacHealth>,
    refusal: Option<String>,
    locks: usize,
    /// The assistant's Mac tools: each path's answer, and the calls made.
    hands: std::collections::HashMap<String, Result<Value, String>>,
    calls: Vec<(String, Value)>,
    /// The browser extension's folder (none: no helper for it), what an install leaves there,
    /// and the zips installed; whether it is off (it answers nothing about the folder), the
    /// words it refuses installs with, whether installs go unanswered, what an install waits
    /// for before it answers, and how many times the folder was asked about.
    folder: Option<ExtensionFolder>,
    installs_as: Option<String>,
    installed: Vec<Vec<u8>>,
    off: bool,
    install_refusal: Option<String>,
    install_lost: bool,
    install_gate: Option<Arc<Notify>>,
    asked: usize,
}

impl FakeMac {
    /// It answers with `health` from now on.
    pub(crate) fn answers(&self, health: MacHealth) {
        self.script.lock().unwrap().health = Some(health);
    }

    /// It refuses to lock, saying `why`.
    pub(crate) fn refuses(&self, why: &str) {
        self.script.lock().unwrap().refusal = Some(why.to_owned());
    }

    /// The helper answers `path` with `answer` (an object) from now on.
    pub(crate) fn hands_answer(&self, path: &str, answer: Value) {
        self.script
            .lock()
            .unwrap()
            .hands
            .insert(path.to_owned(), Ok(answer));
    }

    /// The helper refuses `path`, saying `why`.
    pub(crate) fn hands_refuse(&self, path: &str, why: &str) {
        self.script
            .lock()
            .unwrap()
            .hands
            .insert(path.to_owned(), Err(why.to_owned()));
    }

    /// The Mac tools' calls so far: their paths and bodies.
    pub(crate) fn hands_calls(&self) -> Vec<(String, Value)> {
        self.script.lock().unwrap().calls.clone()
    }

    /// It keeps the extension's folder, holding `version`; an install leaves `installs_as`
    /// there.
    pub(crate) fn keeps_extension(&self, version: Option<&str>, installs_as: &str) {
        let mut script = self.script.lock().unwrap();
        script.folder = Some(ExtensionFolder {
            version: version.map(str::to_owned),
            path: Some("/OpenSecond/Extension".to_owned()),
        });
        script.installs_as = Some(installs_as.to_owned());
    }

    /// The zips installed in the extension's folder so far.
    pub(crate) fn installed(&self) -> Vec<Vec<u8>> {
        self.script.lock().unwrap().installed.clone()
    }

    /// It stops answering about the extension's folder (`true`), or answers again.
    pub(crate) fn turns_off(&self, off: bool) {
        self.script.lock().unwrap().off = off;
    }

    /// It refuses installs from now on, saying `why` (none: it takes them again); the zips sent
    /// still count as installed.
    pub(crate) fn refuses_installs(&self, why: Option<&str>) {
        self.script.lock().unwrap().install_refusal = why.map(str::to_owned);
    }

    /// Its installs go unanswered from now on, as when they take too long (the zips sent still
    /// count as installed, and the folder stays as it was).
    pub(crate) fn loses_installs(&self) {
        self.script.lock().unwrap().install_lost = true;
    }

    /// Each install from now on holds its answer (and leaves the folder as it was) until the
    /// gate returned is opened once for it (`notify_one`).
    pub(crate) fn holds_installs(&self) -> Arc<Notify> {
        let gate = Arc::new(Notify::new());
        self.script.lock().unwrap().install_gate = Some(Arc::clone(&gate));
        gate
    }

    /// The version the extension's folder holds.
    pub(crate) fn folder_version(&self) -> Option<String> {
        let script = self.script.lock().unwrap();
        script
            .folder
            .as_ref()
            .and_then(|folder| folder.version.clone())
    }

    /// How many times it was asked what the extension's folder holds.
    pub(crate) fn asked(&self) -> usize {
        self.script.lock().unwrap().asked
    }

    /// How many times it locked the screen.
    pub(crate) fn locks(&self) -> usize {
        self.script.lock().unwrap().locks
    }
}

impl MacHelper for FakeMac {
    fn extension(&self) -> BoxFuture<'_, Result<ExtensionFolder, MacError>> {
        let mut script = self.script.lock().unwrap();
        script.asked += 1;
        let folder = if script.off {
            Err(MacError::Unreachable("the helper is off".into()))
        } else {
            script.folder.clone().ok_or(MacError::NotSetUp)
        };
        Box::pin(async move { folder })
    }

    fn install_extension(&self, zip: Vec<u8>) -> BoxFuture<'_, Result<ExtensionFolder, MacError>> {
        Box::pin(async move {
            let gate = {
                let mut script = self.script.lock().unwrap();
                if script.off {
                    return Err(MacError::Unreachable("the helper is off".into()));
                }
                script.installed.push(zip);
                script.install_gate.clone()
            };
            if let Some(gate) = gate {
                gate.notified().await;
            }
            let mut script = self.script.lock().unwrap();
            if script.install_lost {
                return Err(MacError::Unreachable("the install took too long".into()));
            }
            if let Some(why) = script.install_refusal.clone() {
                return Err(MacError::Refused(why));
            }
            let version = script.installs_as.clone();
            let folder = script.folder.as_mut().map(|folder| {
                folder.version.clone_from(&version);
                folder.clone()
            });
            folder.ok_or(MacError::NotSetUp)
        })
    }

    fn hands(
        &self,
        path: &str,
        body: Value,
        _wait: std::time::Duration,
    ) -> BoxFuture<'_, Result<serde_json::Map<String, Value>, MacError>> {
        let mut script = self.script.lock().unwrap();
        script.calls.push((path.to_owned(), body));
        let answer = match script.hands.get(path).cloned() {
            Some(Ok(Value::Object(answer))) => Ok(answer),
            Some(Ok(_)) => Ok(serde_json::Map::new()),
            Some(Err(why)) => Err(MacError::Refused(why)),
            None => Err(MacError::Unreachable("the helper is off".into())),
        };
        Box::pin(async move { answer })
    }

    fn health(&self) -> BoxFuture<'_, Result<MacHealth, MacError>> {
        let health = self.script.lock().unwrap().health;
        Box::pin(
            async move { health.ok_or_else(|| MacError::Unreachable("the helper is off".into())) },
        )
    }

    fn lock(&self) -> BoxFuture<'_, Result<(), MacError>> {
        let mut script = self.script.lock().unwrap();
        let done = if let Some(why) = script.refusal.clone() {
            Err(MacError::Refused(why))
        } else {
            script.locks += 1;
            Ok(())
        };
        Box::pin(async move { done })
    }
}
