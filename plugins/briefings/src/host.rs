//! Kernel-supplied storage and cross-service ports for `MeetingPrep` and `NightlyService`.

use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::learning::{Correction, Trial, TrialJudge};
use serde_json::{Map, Value};

/// Failure in a kernel host port consumed by `opensecond-plugin-briefings`.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct BriefingsHostError(pub String);

/// Kernel host port backing [`crate::MeetingPrep`].
pub trait MeetingPrepHost: fmt::Debug + Send + Sync {
    /// Reads a boolean kernel setting by name.
    fn get_bool<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<bool>, BriefingsHostError>>;

    /// Writes a boolean kernel setting by name.
    fn set_bool<'a>(
        &'a self,
        key: &'a str,
        value: bool,
    ) -> BoxFuture<'a, Result<(), BriefingsHostError>>;

    /// Reads the list of recently prepared meeting keys (`title@start`).
    fn get_prepped(&self) -> BoxFuture<'_, Result<Vec<String>, BriefingsHostError>>;

    /// Persists the list of recently prepared meeting keys (`title@start`).
    fn set_prepped(&self, prepped: Vec<String>) -> BoxFuture<'_, Result<(), BriefingsHostError>>;

    /// Lists calendar events starting in `[from, to]`.
    fn calendar_starting(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Map<String, Value>>, BriefingsHostError>>;

    /// Local time zone used to render meeting start times.
    fn zone(&self) -> &TimeZone;

    /// Creates a high-priority assistant prep task and returns its numeric id.
    fn create_prep_task(
        &self,
        title: String,
        body: String,
    ) -> BoxFuture<'_, Result<i64, BriefingsHostError>>;
}

/// Kernel host port backing [`crate::NightlyService`].
pub trait NightlyHost: fmt::Debug + Send + Sync {
    /// Reads a boolean kernel setting by name.
    fn get_bool<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<bool>, BriefingsHostError>>;

    /// Writes a boolean kernel setting by name.
    fn set_bool<'a>(
        &'a self,
        key: &'a str,
        value: bool,
    ) -> BoxFuture<'a, Result<(), BriefingsHostError>>;

    /// Reads the last day the nightly review ran (`YYYY-MM-DD`).
    fn get_last_day(&self) -> BoxFuture<'_, Result<Option<String>, BriefingsHostError>>;

    /// Writes the last day the nightly review ran (`YYYY-MM-DD`).
    fn set_last_day<'a>(&'a self, day: &'a str) -> BoxFuture<'a, Result<(), BriefingsHostError>>;

    /// Rebuilds the owner prompt profile (`_profile.md`).
    fn refresh_profile(&self) -> BoxFuture<'_, Result<(), BriefingsHostError>>;

    /// Reads corrections from the past `days` days.
    fn corrections(&self, days: i64) -> BoxFuture<'_, Result<Vec<Correction>, BriefingsHostError>>;

    /// Lists open trial rules.
    fn trials(&self) -> BoxFuture<'_, Result<Vec<Trial>, BriefingsHostError>>;

    /// Lists untriaged candidate corrections from the past `days` days.
    fn untriaged(&self, days: i64) -> BoxFuture<'_, Result<Vec<Correction>, BriefingsHostError>>;

    /// Lists pending facts awaiting owner confirmation.
    fn pending_facts(&self) -> BoxFuture<'_, Result<Vec<Fact>, BriefingsHostError>>;

    /// Promotes trial `id` into a standing lesson; returns the new lesson id if still open.
    fn keep_trial(
        &self,
        id: i64,
        by: TrialJudge,
    ) -> BoxFuture<'_, Result<Option<i64>, BriefingsHostError>>;

    /// Posts the nightly review prompt into Main room.
    fn post_main_message(&self, text: String) -> BoxFuture<'_, Result<(), BriefingsHostError>>;
}
