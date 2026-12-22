//! What the Lab reads of a kept receipt (pure): the verdict's numbers, and whether it agrees
//! with what the real turn did.

use crate::gate::{GateReceipt, Outcome, Verdict};

/// A kept receipt's detail, if this version can read it.
#[must_use]
pub fn receipt_of(detail_json: &str) -> Option<GateReceipt> {
    serde_json::from_str(detail_json).ok()
}

/// Whether a verdict (its wire name) would spend a turn now: wake or ask.
#[must_use]
pub fn would_wake(verdict: &str) -> bool {
    verdict == Verdict::Wake.as_str() || verdict == Verdict::Ask.as_str()
}

/// Whether a verdict disagrees with the real outcome (wire names): it would have skipped a
/// turn that replied or worked, or spent one that ended `NO_REPLY`. None until the outcome is
/// known (or for a cut turn).
#[must_use]
pub fn disagrees(verdict: &str, outcome: Option<&str>) -> Option<bool> {
    let acted = match outcome.and_then(Outcome::from_name)? {
        Outcome::Replied | Outcome::Worked => true,
        Outcome::NoReply => false,
        Outcome::Cut => return None,
    };
    Some(would_wake(verdict) != acted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_on_a_reply_disagrees_and_a_drop_on_silence_agrees() {
        assert_eq!(disagrees("drop", Some("replied")), Some(true));
        assert_eq!(disagrees("drop", Some("no_reply")), Some(false));
        assert_eq!(disagrees("ask", Some("worked")), Some(false));
        assert_eq!(disagrees("wake", Some("cut")), None);
        assert_eq!(disagrees("wake", None), None);
        assert!(receipt_of("{").is_none());
    }
}
