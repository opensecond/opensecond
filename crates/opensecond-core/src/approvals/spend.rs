//! An agent's spending: what its approved payments add up to in a calendar month, against its
//! cap. The cap can only refuse a payment, never approve one: a payment is the fixed core's,
//! and the owner approves it.

use std::fmt;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_capability::{
    BudgetCap, BudgetError, BudgetLedger, CapabilityError, CurrencyCode, MoneyAmount, PeriodKey,
    PrincipalId, check_budget,
};

use crate::agents::{AgentId, SpendCap};

/// A calendar month, `YYYY-MM`, as spending is summed by.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MonthKey(String);

impl MonthKey {
    /// The month `at` falls in, in `zone` (the server's time zone).
    ///
    /// ```
    /// use jiff::Timestamp;
    /// use jiff::tz::TimeZone;
    /// use opensecond_core::approvals::MonthKey;
    ///
    /// let at: Timestamp = "2026-11-30T23:30:00Z".parse().unwrap();
    /// assert_eq!(MonthKey::of(at, &TimeZone::UTC).as_str(), "2026-11");
    /// assert_eq!(MonthKey::of(at, &TimeZone::fixed(jiff::tz::offset(2))).as_str(), "2026-12");
    /// ```
    #[must_use]
    pub fn of(at: Timestamp, zone: &TimeZone) -> Self {
        let date = zone.to_datetime(at).date();
        Self(format!("{:04}-{:02}", date.year(), date.month()))
    }

    /// The month stored as `text`, if it is `YYYY-MM`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 7 {
            return None;
        }
        PeriodKey::parse(text)
            .ok()
            .map(|period| Self(period.as_str().to_owned()))
    }

    /// Converts this month key into a [`opensecond_capability::PeriodKey`].
    ///
    /// # Errors
    ///
    /// Returns [`opensecond_capability::BudgetError::InvalidPeriod`] if the underlying key is malformed.
    pub fn to_period_key(&self) -> Result<PeriodKey, BudgetError> {
        PeriodKey::parse(&self.0)
    }

    /// The month as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MonthKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Converts a [`SpendCap`] into a [`opensecond_capability::BudgetCap`].
///
/// # Errors
///
/// Returns [`opensecond_capability::BudgetError::InvalidCurrency`] if the cap's currency code is invalid.
pub fn to_budget_cap(cap: &SpendCap) -> Result<BudgetCap, BudgetError> {
    let currency = CurrencyCode::parse(cap.currency.as_str())?;
    Ok(BudgetCap::new(cap.cents, currency))
}

/// Builds a [`opensecond_capability::BudgetLedger`] for `agent`, configuring `cap` when present or
/// leaving the ledger fail-closed with no cap configured when `cap` is `None`.
///
/// # Errors
///
/// Returns [`opensecond_capability::CapabilityError`] if `agent` or `cap.currency` fails validation.
pub fn budget_ledger(
    agent: &AgentId,
    cap: Option<&SpendCap>,
) -> Result<BudgetLedger, CapabilityError> {
    let mut ledger = BudgetLedger::new();
    let principal = PrincipalId::parse(agent.as_str())?;
    if let Some(cap) = cap {
        ledger.set_cap(principal, to_budget_cap(cap)?);
    }
    Ok(ledger)
}

/// Whether a payment of `amount_cents` keeps the month's spending, `spent_cents` so far,
/// within `cap`. No cap: no spending at all.
///
/// ```
/// use opensecond_core::agents::{Currency, SpendCap};
/// use opensecond_core::approvals::within_cap;
///
/// let cap = SpendCap { cents: 10_000, currency: Currency::parse("EUR").unwrap() };
/// assert!(within_cap(9_000, 1_000, Some(&cap)));
/// assert!(!within_cap(9_000, 1_001, Some(&cap)));
/// assert!(!within_cap(0, 1, None));
/// ```
#[must_use]
pub fn within_cap(spent_cents: u64, amount_cents: u64, cap: Option<&SpendCap>) -> bool {
    let Some(cap) = cap else {
        return false;
    };
    let Ok(budget_cap) = to_budget_cap(cap) else {
        return false;
    };
    let Ok(principal) = PrincipalId::parse("agent") else {
        return false;
    };
    let Ok(period) = PeriodKey::parse("1970-01") else {
        return false;
    };
    let amount = MoneyAmount::new(amount_cents, budget_cap.currency.clone());
    check_budget(spent_cents, &amount, Some(&budget_cap), &principal, &period).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Currency;

    fn cap(cents: u64) -> SpendCap {
        SpendCap {
            cents,
            currency: Currency::parse("EUR").unwrap(),
        }
    }

    #[test]
    fn the_cap_refuses_and_nothing_else() {
        assert!(within_cap(0, 10_000, Some(&cap(10_000))));
        assert!(!within_cap(1, 10_000, Some(&cap(10_000))));
        assert!(within_cap(0, 0, Some(&cap(0))));
        assert!(!within_cap(0, 1, Some(&cap(0))));
        assert!(!within_cap(0, 0, None), "no cap: no spending");
        assert!(!within_cap(u64::MAX, 1, Some(&cap(u64::MAX))));
    }

    #[test]
    fn months() {
        let at: Timestamp = "2027-01-01T00:00:00Z".parse().unwrap();
        assert_eq!(MonthKey::of(at, &TimeZone::UTC).as_str(), "2027-01");
        assert_eq!(
            MonthKey::of(at, &TimeZone::fixed(jiff::tz::offset(-1))).as_str(),
            "2026-12"
        );
        assert_eq!(MonthKey::parse("2026-11").unwrap().to_string(), "2026-11");
        for bad in ["2026-13", "2026-1", "26-11", "2026/11", "2026-11-01", ""] {
            assert_eq!(MonthKey::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn bayt_period_cap_and_budget_ledger_fail_closed() {
        let agent = AgentId::parse("client-a").unwrap();
        let month = MonthKey::parse("2026-12").unwrap();
        let period = month.to_period_key().unwrap();
        assert_eq!(period.as_str(), "2026-12");

        let eur = CurrencyCode::parse("EUR").unwrap();
        let usd = CurrencyCode::parse("USD").unwrap();
        let principal = PrincipalId::parse(agent.as_str()).unwrap();

        let no_cap_ledger = budget_ledger(&agent, None).unwrap();
        assert!(matches!(
            no_cap_ledger.check(&principal, &period, &MoneyAmount::new(1, eur.clone())),
            Err(BudgetError::NoCapConfigured { .. })
        ));

        let spend_cap = cap(10_000);
        assert_eq!(
            to_budget_cap(&spend_cap).unwrap(),
            BudgetCap::new(10_000, eur.clone())
        );

        let mut ledger = budget_ledger(&agent, Some(&spend_cap)).unwrap();
        assert_eq!(
            ledger
                .record_spend(&principal, &period, &MoneyAmount::new(4_000, eur.clone()))
                .unwrap(),
            6_000
        );
        assert!(matches!(
            ledger.record_spend(&principal, &period, &MoneyAmount::new(6_001, eur)),
            Err(BudgetError::CapExceeded { .. })
        ));
        assert!(matches!(
            ledger.check(&principal, &period, &MoneyAmount::new(100, usd)),
            Err(BudgetError::CurrencyMismatch { .. })
        ));
    }
}
