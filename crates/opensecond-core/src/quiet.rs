//! Quiet hours: the time-of-day window during which background wakes and event replies stay
//! silent on the owner's phones.

use jiff::Timestamp;
use jiff::civil::Time;
use jiff::tz::TimeZone;

/// Parsed `HH:MM` quiet-hours window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuietHours {
    /// When they start.
    pub from: Time,
    /// When they end.
    pub to: Time,
}

impl QuietHours {
    /// Whether `at` (a time of day) is inside them.
    #[must_use]
    pub fn contains(&self, at: Time) -> bool {
        if self.from > self.to {
            at >= self.from || at < self.to
        } else {
            at >= self.from && at < self.to
        }
    }
}

/// `HH:MM` as a time of day; none for anything else.
#[must_use]
pub fn hour_minute(text: &str) -> Option<Time> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: i8 = hours.parse().ok()?;
    let minutes: i8 = minutes.parse().ok()?;
    Time::new(hours, minutes, 0, 0).ok()
}

/// Setting key storing the owner's quiet hours.
pub const QUIET_KEY: &str = "quiet";

/// Quiet hours: from `from` up to `to` (`HH:MM`, possibly past midnight).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Quiet {
    /// When they start.
    pub from: String,
    /// When they end.
    pub to: String,
}

impl Quiet {
    /// Parses `from` and `to` as [`QuietHours`]; returns `None` if either is not valid `HH:MM`.
    #[must_use]
    pub fn hours(&self) -> Option<QuietHours> {
        Some(QuietHours {
            from: hour_minute(&self.from)?,
            to: hour_minute(&self.to)?,
        })
    }

    /// Whether `now`, interpreted in `zone`, falls inside these quiet hours. Unparseable times
    /// return `false`.
    #[must_use]
    pub fn is_active_at(&self, now: Timestamp, zone: &TimeZone) -> bool {
        let Some(hours) = self.hours() else {
            return false;
        };
        let local = now.to_zoned_datetime(zone.clone()).time();
        hours.contains(local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn key_matches_persisted_setting() {
        assert_eq!(QUIET_KEY, "quiet");
    }

    #[test]
    fn same_day_window_boundaries() {
        let lunch = Quiet {
            from: "12:00".to_owned(),
            to: "13:00".to_owned(),
        };
        assert!(!lunch.is_active_at(at("2026-10-21T11:59:59Z"), &TimeZone::UTC));
        assert!(lunch.is_active_at(at("2026-10-21T12:00:00Z"), &TimeZone::UTC));
        assert!(lunch.is_active_at(at("2026-10-21T12:30:00Z"), &TimeZone::UTC));
        assert!(!lunch.is_active_at(at("2026-10-21T13:00:00Z"), &TimeZone::UTC));
    }

    #[test]
    fn overnight_window_respects_time_zone() {
        let night = Quiet {
            from: "23:00".to_owned(),
            to: "07:00".to_owned(),
        };
        let minus_five = TimeZone::fixed(jiff::tz::offset(-5));
        assert!(!night.is_active_at(at("2026-10-22T03:59:00Z"), &minus_five));
        assert!(night.is_active_at(at("2026-10-22T04:00:00Z"), &minus_five));
        assert!(night.is_active_at(at("2026-10-22T11:59:00Z"), &minus_five));
        assert!(!night.is_active_at(at("2026-10-22T12:00:00Z"), &minus_five));
    }

    #[test]
    fn unparseable_times_are_never_active() {
        for (from, to) in [("bad", "07:00"), ("23:00", "24:00"), ("7:00", "08:00")] {
            let quiet = Quiet {
                from: from.to_owned(),
                to: to.to_owned(),
            };
            assert!(quiet.hours().is_none());
            assert!(!quiet.is_active_at(at("2026-10-21T07:30:00Z"), &TimeZone::UTC));
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn serde_round_trips_expected_json() {
        let quiet = Quiet {
            from: "23:00".to_owned(),
            to: "07:00".to_owned(),
        };
        let json = serde_json::to_value(&quiet).unwrap();
        assert_eq!(json, serde_json::json!({ "from": "23:00", "to": "07:00" }));
        assert_eq!(serde_json::from_value::<Quiet>(json).unwrap(), quiet);
    }
}
