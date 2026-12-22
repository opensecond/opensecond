//! Pure helpers for Developer Mode's Lab Inspector to decode stored Compact receipts.

use crate::receipt::CompactReceipt;

/// Decodes a stored receipt JSON string, returning `None` for missing or unreadable payloads.
#[must_use]
pub fn receipt_of(raw_json: &str) -> Option<CompactReceipt> {
    serde_json::from_str(raw_json).ok()
}

/// Whether `receipt_json` carries a true `cache_surprise` fact.
#[must_use]
pub fn is_cache_surprise(receipt: &CompactReceipt) -> bool {
    receipt
        .facts
        .iter()
        .any(|f| f.key == "cache_surprise" && f.value == "true")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_receipt_and_ignores_invalid_json() {
        assert!(receipt_of("{").is_none());
        let raw = r#"{"decision":"fire","acted":true,"summary":"Started fresh","anomaly":true,"numbers":[],"facts":[{"key":"cache_surprise","value":"true"}]}"#;
        let parsed = receipt_of(raw).expect("valid receipt");
        assert_eq!(parsed.decision, "fire");
        assert!(parsed.acted);
        assert!(is_cache_surprise(&parsed));
    }
}
