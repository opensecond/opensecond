//! The household server fake for family room tests and [`crate::common::TestApp`].
#![expect(clippy::unwrap_used, reason = "tests: a failure fails the test")]

use std::collections::HashMap;
use std::sync::Mutex;

use futures_util::future::BoxFuture;
use opensecond_plugin_family::FamilyDirectory;

/// One family member's device key.
pub(crate) const SAM: &str = "sam-device-key-0123456789abcdef0123456789";
/// Another's.
pub(crate) const LEE: &str = "lee-device-key-0123456789abcdef0123456789";

/// The household server of the tests: it knows two family members' keys.
#[derive(Debug)]
pub(crate) struct FakeFamily {
    keys: Mutex<HashMap<String, String>>,
}

impl Default for FakeFamily {
    fn default() -> Self {
        let keys = [(SAM, "sam"), (LEE, "lee")]
            .into_iter()
            .map(|(key, person)| (key.to_owned(), person.to_owned()))
            .collect();
        Self {
            keys: Mutex::new(keys),
        }
    }
}

impl FamilyDirectory for FakeFamily {
    fn who_is<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move { self.keys.lock().unwrap().get(key).cloned() })
    }
}
