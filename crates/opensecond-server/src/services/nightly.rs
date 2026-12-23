//! Kernel host adapter bridging `opensecond-plugin-briefings`'s [`NightlyService`] to
//! `SettingStore`, `LearningService`, `FactService`, `ProfileService`, and `TalkService`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::tz::TimeZone;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::learning::{Correction, Trial, TrialJudge};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{SettingKey, SettingStore};
use opensecond_plugin_briefings::BriefingsPlugin;
pub use opensecond_plugin_briefings::{
    AT, BriefingsHostError, NIGHTLY_ON_KEY, Night, NightlyError, NightlyHost, NightlyService,
    WEEKLY,
};

use super::facts::FactService;
use super::learning::LearningService;
use super::profile::ProfileService;
use super::talk::TalkService;

/// Whether the nightly review runs (on unless turned off).
pub const ON: SettingKey<bool> = SettingKey::new(NIGHTLY_ON_KEY);
const LAST: SettingKey<String> = SettingKey::new("memoryNightlyAt");

/// Dependencies bundled to construct the kernel-backed [`NightlyService`].
#[derive(Clone, Debug)]
pub struct NightlyParts {
    /// Where the switch and last run date are kept.
    pub settings: SettingStore,
    /// The corrections and rules.
    pub learning: LearningService,
    /// The facts.
    pub facts: FactService,
    /// The profile service.
    pub profile: ProfileService,
    /// Main's assistant talk service.
    pub talk: TalkService,
    /// Clock.
    pub clock: Arc<dyn Clock>,
    /// Server local time zone.
    pub zone: TimeZone,
}

/// Builds a [`NightlyService`] backed by kernel services and bound to `briefings` when present.
#[must_use]
pub fn build_nightly_service(
    parts: NightlyParts,
    briefings: Option<&BriefingsPlugin>,
) -> NightlyService {
    let clock = Arc::clone(&parts.clock);
    let zone = parts.zone.clone();
    let host: Arc<dyn NightlyHost> = Arc::new(KernelNightlyHost {
        settings: parts.settings,
        learning: parts.learning,
        facts: parts.facts,
        profile: parts.profile,
        talk: parts.talk,
    });
    match briefings {
        Some(plugin) => plugin.build_nightly(host, clock, zone),
        None => NightlyService::new(host, clock, zone),
    }
}

#[derive(Clone, Debug)]
struct KernelNightlyHost {
    settings: SettingStore,
    learning: LearningService,
    facts: FactService,
    profile: ProfileService,
    talk: TalkService,
}

impl NightlyHost for KernelNightlyHost {
    fn get_bool<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<bool>, BriefingsHostError>> {
        let key: SettingKey<bool> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn set_bool<'a>(
        &'a self,
        key: &'a str,
        value: bool,
    ) -> BoxFuture<'a, Result<(), BriefingsHostError>> {
        let key: SettingKey<bool> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .set(&key, &value)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn get_last_day(&self) -> BoxFuture<'_, Result<Option<String>, BriefingsHostError>> {
        Box::pin(async move {
            self.settings
                .get(&LAST)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn set_last_day<'a>(&'a self, day: &'a str) -> BoxFuture<'a, Result<(), BriefingsHostError>> {
        Box::pin(async move {
            self.settings
                .set(&LAST, &day.to_owned())
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn refresh_profile(&self) -> BoxFuture<'_, Result<(), BriefingsHostError>> {
        Box::pin(async move {
            self.profile
                .profile()
                .await
                .map(|_| ())
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn corrections(&self, days: i64) -> BoxFuture<'_, Result<Vec<Correction>, BriefingsHostError>> {
        Box::pin(async move {
            self.learning
                .corrections(days)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn trials(&self) -> BoxFuture<'_, Result<Vec<Trial>, BriefingsHostError>> {
        Box::pin(async move {
            self.learning
                .trials()
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn untriaged(&self, days: i64) -> BoxFuture<'_, Result<Vec<Correction>, BriefingsHostError>> {
        Box::pin(async move {
            self.learning
                .untriaged(days)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn pending_facts(&self) -> BoxFuture<'_, Result<Vec<Fact>, BriefingsHostError>> {
        Box::pin(async move {
            Ok(self
                .facts
                .facts(None)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))?
                .into_iter()
                .filter(|fact| fact.pending)
                .collect())
        })
    }

    fn keep_trial(
        &self,
        id: i64,
        by: TrialJudge,
    ) -> BoxFuture<'_, Result<Option<i64>, BriefingsHostError>> {
        Box::pin(async move {
            self.learning
                .keep_trial(id, by)
                .await
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }

    fn post_main_message(&self, text: String) -> BoxFuture<'_, Result<(), BriefingsHostError>> {
        Box::pin(async move {
            self.talk
                .post(RoomId::MAIN, text)
                .await
                .map(|_| ())
                .map_err(|err| BriefingsHostError(err.to_string()))
        })
    }
}
