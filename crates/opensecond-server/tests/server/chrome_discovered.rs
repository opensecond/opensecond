//! `GET /api/chrome/discovered`: local + runner `Local State` profile discovery cross-referenced
//! against paired `chrome_devices` rows without leaking browser secrets or tokens.

use std::sync::Arc;

use opensecond_api::chrome::DiscoveredChromeProfilesPage;
use opensecond_api::paths;
use opensecond_core::chrome_profiles::DiscoveredBrowserProfile;
use opensecond_db::Database;
use opensecond_plugin_hands::chrome::ChromeProfileDiscoverer;
use opensecond_plugin_hands::{
    ChromeProfileAbout, ChromeProfileStore as _, HANDS_PLUGIN_ID, PluginChromeProfileStore,
};
use opensecond_plugin_sdk::PluginStoreHandle;
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::DbPluginStorage;
use serde_json::json;

use crate::common::{Call, TestApp};

#[derive(Debug)]
struct StaticDiscoverer(Vec<DiscoveredBrowserProfile>);

impl ChromeProfileDiscoverer for StaticDiscoverer {
    fn discover(&self) -> Vec<DiscoveredBrowserProfile> {
        self.0.clone()
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end Chrome Local State and runner discovery check"
)]
pub(crate) async fn chrome_discovered_lists_local_and_runner_profiles_with_pairing_status() {
    let discoverer = Arc::new(StaticDiscoverer(vec![
        DiscoveredBrowserProfile {
            browser: "chrome".to_owned(),
            browser_label: "Google Chrome".to_owned(),
            profile_dir: "Default".to_owned(),
            name: "Personal".to_owned(),
            gaia_email: Some("ada@example.com".to_owned()),
            is_active: true,
            is_default: true,
        },
        DiscoveredBrowserProfile {
            browser: "chrome".to_owned(),
            browser_label: "Google Chrome".to_owned(),
            profile_dir: "Profile 1".to_owned(),
            name: "Work".to_owned(),
            gaia_email: Some("work@example.com".to_owned()),
            is_active: false,
            is_default: false,
        },
    ]));

    let app = TestApp::with_dependencies(AuthMode::Enforce, move |mut deps, _| {
        deps.chrome_discoverer = Some(Arc::clone(&discoverer) as _);
        deps
    })
    .await;

    // 401 when unauthenticated.
    assert_eq!(
        app.call(Call::get(paths::CHROME_DISCOVERED)).await.status,
        401
    );

    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    // Seed one paired Chrome extension profile matching ada@example.com.
    let chrome = PluginChromeProfileStore::new(PluginStoreHandle::new(Arc::new(
        DbPluginStorage::new(db.plugin_store(HANDS_PLUGIN_ID).unwrap()),
    )));
    let paired_row = chrome
        .insert("personal", "Personal", "token-hash-1", app.clock_now())
        .await
        .unwrap();
    chrome
        .about(
            paired_row.id,
            ChromeProfileAbout {
                email: Some("ada@example.com".to_owned()),
                ..ChromeProfileAbout::default()
            },
        )
        .await
        .unwrap();

    // Expose a connected runner serving GET /chrome/profiles.
    app.runners.on(&[("studio", "Studio Mac", "tok-studio")]);
    app.runners.answer(
        "studio",
        "/chrome/profiles",
        json!({
            "machine": "studio",
            "profiles": [
                {
                    "browser": "brave",
                    "browserLabel": "Brave",
                    "profileDir": "Default",
                    "name": "Studio Default",
                    "gaiaEmail": "studio@example.com",
                    "isActive": true,
                    "isDefault": true
                }
            ]
        }),
    );

    let res = app
        .call(Call::get(paths::CHROME_DISCOVERED).token(&session))
        .await;
    assert_eq!(res.status, 200, "{}", res.text);
    assert!(!res.text.contains("token-hash-1"));
    assert!(!res.text.contains("encrypted_key"));

    let page: DiscoveredChromeProfilesPage = res.read_as();
    assert_eq!(page.profiles.len(), 3);

    let local_paired = page
        .profiles
        .iter()
        .find(|p| p.machine.is_none() && p.profile_dir == "Default")
        .unwrap();
    assert!(local_paired.paired);
    assert_eq!(
        local_paired
            .profile_id
            .map(opensecond_api::ids::ChromeProfileId::get),
        Some(paired_row.id)
    );
    assert_eq!(
        local_paired.connection_id.as_deref(),
        Some(format!("chrome:{}", paired_row.id).as_str())
    );

    let local_unpaired = page
        .profiles
        .iter()
        .find(|p| p.machine.is_none() && p.profile_dir == "Profile 1")
        .unwrap();
    assert!(!local_unpaired.paired);
    assert_eq!(local_unpaired.profile_id, None);
    assert_eq!(local_unpaired.connection_id, None);

    let remote = page
        .profiles
        .iter()
        .find(|p| p.machine.as_deref() == Some("studio"))
        .unwrap();
    assert_eq!(remote.browser, "brave");
    assert!(!remote.paired);
    assert_eq!(remote.gaia_email.as_deref(), Some("studio@example.com"));
}
