//! Unit tests for runner session parsing, account normalization, and session id validation.

use serde_json::json;

use super::parse::{account_of, is_session_id, step_line};
use super::types::{SessionError, SessionId};

#[test]
fn a_step_reads_as_one_plain_line() {
    assert_eq!(
        step_line(&json!({ "kind": "user", "by": "owner", "text": "Fix  it" })).as_deref(),
        Some("[owner] Fix it")
    );
    assert_eq!(
        step_line(&json!({ "kind": "tool", "doing": "Reading", "summary": "a.rs" })).as_deref(),
        Some("  · Reading: a.rs")
    );
    assert_eq!(step_line(&json!({ "kind": "result", "text": "ok" })), None);
    assert_eq!(
        step_line(&json!({ "kind": "end", "n": 2, "outcome": "completed" })).as_deref(),
        Some("— turn 2 completed")
    );
    assert_eq!(
        step_line(&json!({ "kind": "question", "questions": [
            { "question": "Which?", "options": [{ "label": "A" }, { "label": "B" }] }
        ] }))
        .as_deref(),
        Some("[the agent asks the person] Which? (A / B)")
    );
}

#[test]
fn an_account_drops_its_login() {
    let account = account_of(
        "build",
        &json!({ "id": "a", "name": "A", "loggedIn": true, "login": "secret", "used5h": 12.5,
                 "resets5h": "2026-11-25T10:00:00Z", "enabled": false }),
    )
    .unwrap();
    assert_eq!(account.machine, "build");
    assert!(account.logged_in);
    assert!(!account.enabled);
    assert_eq!(account.used5h, Some(12.5));
    assert!(account.resets5h.is_some());
    assert_eq!(account_of("build", &json!({ "name": "no id" })), None);
}

#[test]
fn a_session_id_is_r_and_8_hex_digits() {
    assert!(is_session_id("r-1a2b3c4d"));
    assert!(!is_session_id("r-1a2b"));
    assert!(!is_session_id("r-1A2B3C4D"));
    assert!(!is_session_id("t-1a2b3c4d"));
}

#[test]
fn only_r_and_lowercase_hex_digits_go_into_a_runner_s_path() {
    for id in ["r-1", "r-1a2b3c4d", "r-0123456789abcdef0123456789abcdef"] {
        assert_eq!(SessionId::parse(id).unwrap().as_str(), id);
    }
    for id in [
        "",
        "r-",
        "1a2b",
        "r-1A2B",
        "r-../jobs/stop?",
        "r-1a/../off#",
        "../files?path=x&",
        "r-1a%2f",
        "r-0123456789abcdef0123456789abcdef0",
    ] {
        assert!(
            matches!(SessionId::parse(id), Err(SessionError::Refused(_))),
            "{id}"
        );
    }
}
