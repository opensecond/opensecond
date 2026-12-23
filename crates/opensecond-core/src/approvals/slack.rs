//! Slack's request signatures: how a button click on an approval DM proves it came from Slack.
//!
//! Slack signs each request with the workspace's signing secret: `X-Slack-Signature: v0=<hex>`,
//! the HMAC-SHA256 over `v0:<X-Slack-Request-Timestamp>:<body>`. A request more than five
//! minutes from the server's clock is refused, as Slack advises, so it can't be replayed.

use jiff::Timestamp;
use serde_json::{Value, json};
use url::form_urlencoded;

use super::approver::{Approver, ApproverRecord, SlackIdentity};
use super::mac::{SignatureError, check_hex, fresh, hmac};
use super::request::ApprovalRequest;
use super::state::Decision;
use crate::ApprovalId;

/// The header carrying the timestamp.
pub const TIMESTAMP_HEADER: &str = "x-slack-request-timestamp";
/// The header carrying the signature.
pub const SIGNATURE_HEADER: &str = "x-slack-signature";
/// The button `action_id` that approves a request.
pub const APPROVE_ACTION: &str = "approve";
/// The button `action_id` that rejects a request.
pub const REJECT_ACTION: &str = "reject";
/// The signature scheme's version.
const SCHEME: &str = "v0";

/// Structured fields parsed from a Slack `block_actions` approval button click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSlackClick {
    /// Clicked Slack user ID.
    pub user: String,
    /// Decision corresponding to the clicked button.
    pub decision: Decision,
    /// Approval request ID encoded in the button value.
    pub request_id: ApprovalId,
    /// Hex-encoded payload hash encoded in the button value.
    pub payload_hash_hex: String,
    /// Channel containing the clicked message, when provided.
    pub channel_id: Option<String>,
    /// Message timestamp of the clicked message, when provided.
    pub message_ts: Option<String>,
}

/// Errors returned by [`parse_slack_click`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SlackClickError {
    /// Click payload did not include a user ID.
    #[error("the click names no user")]
    MissingUser,
    /// Click action or button value was not an approval button.
    #[error("not an approval's button")]
    NotApprovalButton,
    /// Approval request ID in the button value was malformed.
    #[error("no such approval request")]
    UnknownRequest,
}

/// Errors returned by [`authorize_slack_click`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SlackAuthError {
    /// Clicking Slack identity is not among the request's approvers.
    #[error("only the request's approver decides it")]
    NotApprover,
    /// Clicked button was not on the Slack message posted for this request.
    #[error("the button is not on the request's own message")]
    WrongMessage,
}

/// Text inputs required to render an approval DM's Slack Block Kit layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackDmSpec<'a> {
    /// Heading line naming the requesting agent and action kind.
    pub heading: &'a str,
    /// Plain summary line.
    pub summary: &'a str,
    /// Optional exact preformatted text.
    pub text: Option<&'a str>,
    /// File description lines shown in the context block.
    pub file_lines: &'a [String],
    /// Value attached to both Approve and Reject buttons (`<id>.<hash>`).
    pub button_value: &'a str,
}

/// The name of the secret holding a Slack workspace's signing secret: `slack-<team>-signing`,
/// the team id in lower case.
#[must_use]
pub fn signing_secret_name(team: &str) -> String {
    format!("slack-{}-signing", team.to_ascii_lowercase())
}

/// Parses a positive base-10 approval request ID from raw route/button text.
#[must_use]
pub fn parse_request_id(text: &str) -> Option<ApprovalId> {
    text.parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && text.bytes().all(|b| b.is_ascii_digit()))
        .map(ApprovalId::new)
}

/// Parses Slack's `application/x-www-form-urlencoded` interactivity body into its JSON `payload`.
#[must_use]
pub fn parse_form_payload(body: &[u8]) -> Option<Value> {
    form_urlencoded::parse(body)
        .find(|(name, _)| name == "payload")
        .and_then(|(_, payload)| serde_json::from_str(&payload).ok())
}

/// Returns whether `text` is a valid Slack workspace identifier (2..=32 ASCII uppercase/digits).
#[must_use]
pub fn is_slack_id(text: &str) -> bool {
    (2..=32).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Parses a Slack `block_actions` payload into a [`ParsedSlackClick`].
///
/// # Errors
///
/// Returns [`SlackClickError`] when required user, action, button value, or request ID fields
/// are missing or malformed.
pub fn parse_slack_click(payload: &Value) -> Result<ParsedSlackClick, SlackClickError> {
    let user = payload["user"]["id"]
        .as_str()
        .ok_or(SlackClickError::MissingUser)?;
    let action = &payload["actions"][0];
    let decision = match action["action_id"].as_str() {
        Some(APPROVE_ACTION) => Decision::Approve,
        Some(REJECT_ACTION) => Decision::Reject,
        _ => return Err(SlackClickError::NotApprovalButton),
    };
    let (id_text, hash_hex) = action["value"]
        .as_str()
        .and_then(|value| value.split_once('.'))
        .ok_or(SlackClickError::NotApprovalButton)?;
    let request_id = parse_request_id(id_text).ok_or(SlackClickError::UnknownRequest)?;
    let container = &payload["container"];
    Ok(ParsedSlackClick {
        user: user.to_owned(),
        decision,
        request_id,
        payload_hash_hex: hash_hex.to_owned(),
        channel_id: container["channel_id"].as_str().map(str::to_owned),
        message_ts: container["message_ts"].as_str().map(str::to_owned),
    })
}

/// Verifies that `clicked` belongs to one of `approvers` for `request` and that the click
/// occurred on the exact Slack message posted for that approver (checking per-approver
/// `slack_posts`, or legacy single-post `shown` when `slack_posts` is empty).
///
/// # Errors
///
/// Returns [`SlackAuthError::NotApprover`] or [`SlackAuthError::WrongMessage`].
pub fn authorize_slack_click(
    request: &ApprovalRequest,
    approvers: &[ApproverRecord],
    clicked: &SlackIdentity,
    channel_id: Option<&str>,
    message_ts: Option<&str>,
) -> Result<(), SlackAuthError> {
    let matching: Vec<&ApproverRecord> = approvers
        .iter()
        .filter(|record| record.slack.as_ref() == Some(clicked))
        .collect();
    if matching.is_empty() {
        return Err(SlackAuthError::NotApprover);
    }
    let on_its_message = matching.iter().any(|record| {
        if request.slack_posts.is_empty() {
            matches!(&request.approver, Approver::External(id) if *id == record.id)
                && request.shown.as_ref().is_some_and(|shown| {
                    channel_id == Some(shown.channel.as_str())
                        && message_ts == Some(shown.ts.as_str())
                })
        } else {
            request.slack_posts.iter().any(|posted| {
                posted.approver == record.id
                    && channel_id == Some(posted.post.channel.as_str())
                    && message_ts == Some(posted.post.ts.as_str())
            })
        }
    });
    if on_its_message {
        Ok(())
    } else {
        Err(SlackAuthError::WrongMessage)
    }
}

fn plain(text: &str) -> Value {
    json!({ "type": "plain_text", "text": text, "emoji": false })
}

fn plain_section(text: &str) -> Value {
    json!({ "type": "section", "text": plain(text) })
}

/// Renders the Slack Block Kit array for an approval request DM.
#[must_use]
pub fn request_blocks(spec: &SlackDmSpec<'_>) -> Value {
    let mut blocks = vec![plain_section(spec.heading), plain_section(spec.summary)];
    if let Some(text) = spec.text {
        blocks.push(json!({
            "type": "rich_text",
            "elements": [{
                "type": "rich_text_preformatted",
                "elements": [{ "type": "text", "text": text }],
            }],
        }));
    }
    let context: Vec<Value> = spec.file_lines.iter().map(|line| plain(line)).collect();
    if !context.is_empty() {
        blocks.push(json!({ "type": "context", "elements": context }));
    }
    blocks.push(json!({
        "type": "actions",
        "elements": [
            {
                "type": "button",
                "action_id": APPROVE_ACTION,
                "style": "primary",
                "text": plain("Approve"),
                "value": spec.button_value,
            },
            {
                "type": "button",
                "action_id": REJECT_ACTION,
                "style": "danger",
                "text": plain("Reject"),
                "value": spec.button_value,
            },
        ],
    }));
    Value::Array(blocks)
}

/// Checks a Slack request's `timestamp` and `signature` headers over its raw `body`, at `now`.
///
/// # Errors
///
/// [`SignatureError`].
pub fn verify(
    signing_secret: &[u8],
    timestamp: &str,
    signature: &str,
    body: &[u8],
    now: Timestamp,
) -> Result<(), SignatureError> {
    let at = fresh(timestamp, now)?;
    let head = format!("{SCHEME}:{at}:");
    check_hex(
        hmac(signing_secret, &[head.as_bytes(), body]),
        SCHEME,
        signature,
    )
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    /// Slack's own example of a signed request (its "Verifying requests from Slack" guide).
    const SECRET: &[u8] = b"8f742231b10e8888abcd99yyyzzz85a5";
    const TIMESTAMP: &str = "1531420618";
    const BODY: &[u8] = b"token=xyzz0WbapA4vBCDEFasx0q6G&team_id=T1DC2JH3J&team_domain=testteamnow&channel_id=G8PSS9T3V&channel_name=foobar&user_id=U2CERLKJA&user_name=roadrunner&command=%2Fwebhook-collect&text=&response_url=https%3A%2F%2Fhooks.slack.com%2Fcommands%2FT1DC2JH3J%2F397700885554%2F96rGlfmibIGlgcZRskXaIFfN&trigger_id=398738663015.47445629121.803a0bc887a14d10d2c447fce8b6703c";
    const SIGNATURE: &str = "v0=a2114d57b48eac39b9ad189dd8316235a7b4a8d21a10bd27519666489c69b503";

    fn now() -> Timestamp {
        Timestamp::from_second(1_531_420_618).unwrap()
    }

    #[test]
    fn slacks_example_verifies() {
        assert_eq!(verify(SECRET, TIMESTAMP, SIGNATURE, BODY, now()), Ok(()));
    }

    #[test]
    fn a_changed_body_or_secret_fails() {
        assert_eq!(
            verify(SECRET, TIMESTAMP, SIGNATURE, b"token=other", now()),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(b"another secret", TIMESTAMP, SIGNATURE, BODY, now()),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn an_old_request_is_refused() {
        let later = now() + SignedDuration::from_mins(6);
        assert_eq!(
            verify(SECRET, TIMESTAMP, SIGNATURE, BODY, later),
            Err(SignatureError::Stale)
        );
    }

    #[test]
    fn the_signing_secrets_name() {
        assert_eq!(signing_secret_name("T0EXAMPLE"), "slack-t0example-signing");
    }

    #[test]
    fn ids_and_payloads_are_read_strictly() {
        assert_eq!(parse_request_id("7"), Some(ApprovalId::new(7)));
        assert_eq!(parse_request_id("+7"), None);
        assert_eq!(parse_request_id("0"), None);
        assert_eq!(parse_request_id("{id}"), None);
        let body = b"payload=%7B%22team%22%3A%7B%22id%22%3A%22T0EXAMPLE%22%7D%7D";
        assert_eq!(parse_form_payload(body).unwrap()["team"]["id"], "T0EXAMPLE");
        assert!(parse_form_payload(b"other=1").is_none());
        assert!(is_slack_id("T0EXAMPLE") && !is_slack_id("t0example") && !is_slack_id("../x"));
    }

    #[test]
    fn parses_slack_click_payloads_strictly() {
        let click = parse_slack_click(&json!({
            "user": { "id": "U0ALICE" },
            "actions": [{ "action_id": APPROVE_ACTION, "value": "42.deadbeef" }],
            "container": { "channel_id": "D1", "message_ts": "100.1" },
        }))
        .unwrap();
        assert_eq!(click.request_id, ApprovalId::new(42));
        assert_eq!(click.decision, Decision::Approve);
        assert_eq!(click.payload_hash_hex, "deadbeef");
        assert_eq!(
            parse_slack_click(&json!({ "actions": [] })),
            Err(SlackClickError::MissingUser)
        );
        assert_eq!(
            parse_slack_click(&json!({
                "user": { "id": "U0ALICE" },
                "actions": [{ "action_id": "other", "value": "42.deadbeef" }]
            })),
            Err(SlackClickError::NotApprovalButton)
        );
        assert_eq!(
            parse_slack_click(&json!({
                "user": { "id": "U0ALICE" },
                "actions": [{ "action_id": REJECT_ACTION, "value": "0.deadbeef" }]
            })),
            Err(SlackClickError::UnknownRequest)
        );
    }

    #[test]
    fn authorizes_legacy_and_multi_post_slack_clicks() {
        use super::super::approver::ApproverId;
        use super::super::kind::ActionKind;
        use super::super::payload::Sha256Digest;
        use super::super::request::{ApproverSlackPost, SlackPost};
        use super::super::state::RequestState;
        use crate::agents::AgentId;

        let alice_id = ApproverId::parse("alice").unwrap();
        let bob_id = ApproverId::parse("bob").unwrap();
        let alice_slack = SlackIdentity {
            workspace: "T0TEAM".to_owned(),
            user: "U0ALICE".to_owned(),
        };
        let approvers = vec![
            ApproverRecord {
                id: alice_id.clone(),
                name: "Alice".to_owned(),
                slack: Some(alice_slack.clone()),
                webhook: None,
                link: false,
            },
            ApproverRecord {
                id: bob_id.clone(),
                name: "Bob".to_owned(),
                slack: Some(SlackIdentity {
                    workspace: "T0TEAM".to_owned(),
                    user: "U0BOB".to_owned(),
                }),
                webhook: None,
                link: false,
            },
        ];

        let mut req = ApprovalRequest {
            id: ApprovalId::new(42),
            agent: AgentId::MAIN,
            kind: ActionKind::Deploy,
            target: "org/repo".to_owned(),
            summary: "Deploy staging".to_owned(),
            text: None,
            files: Vec::new(),
            payload_hash: Sha256Digest::of(b"p"),
            approver: Approver::External(alice_id.clone()),
            amount_cents: None,
            task: None,
            state: RequestState::Pending,
            state_reason: None,
            source_ref: None,
            created_at: now(),
            decided: None,
            used: None,
            closed_at: None,
            shown: Some(SlackPost {
                channel: "D1".to_owned(),
                ts: "100.1".to_owned(),
            }),
            slack_posts: Vec::new(),
        };
        assert_eq!(
            authorize_slack_click(&req, &approvers, &alice_slack, Some("D1"), Some("100.1")),
            Ok(())
        );
        assert_eq!(
            authorize_slack_click(&req, &approvers, &alice_slack, Some("D1"), Some("999.9")),
            Err(SlackAuthError::WrongMessage)
        );
        assert_eq!(
            authorize_slack_click(
                &req,
                &approvers,
                &SlackIdentity {
                    workspace: "T0TEAM".to_owned(),
                    user: "U0OTHER".to_owned(),
                },
                Some("D1"),
                Some("100.1")
            ),
            Err(SlackAuthError::NotApprover)
        );

        req.approver = Approver::AnyOf(vec![alice_id.clone(), bob_id.clone()]);
        req.slack_posts.push(ApproverSlackPost {
            approver: bob_id,
            post: SlackPost {
                channel: "D2".to_owned(),
                ts: "200.2".to_owned(),
            },
        });
        assert_eq!(
            authorize_slack_click(&req, &approvers, &alice_slack, Some("D2"), Some("200.2")),
            Err(SlackAuthError::WrongMessage)
        );
        req.slack_posts.push(ApproverSlackPost {
            approver: alice_id,
            post: SlackPost {
                channel: "D3".to_owned(),
                ts: "300.3".to_owned(),
            },
        });
        assert_eq!(
            authorize_slack_click(&req, &approvers, &alice_slack, Some("D3"), Some("300.3")),
            Ok(())
        );
    }

    #[test]
    fn request_blocks_include_optional_text_files_and_action_buttons() {
        let lines = vec!["report.pdf, 1024 bytes".to_owned()];
        let blocks = request_blocks(&SlackDmSpec {
            heading: "Agent asks for approval",
            summary: "Send report",
            text: Some("Exact words"),
            file_lines: &lines,
            button_value: "7.abc",
        });
        let arr = blocks.as_array().unwrap();
        assert_eq!(arr.len(), 5);
        assert_eq!(arr[2]["type"], "rich_text");
        assert_eq!(arr[3]["type"], "context");
        assert_eq!(arr[4]["elements"][0]["action_id"], APPROVE_ACTION);
        assert_eq!(arr[4]["elements"][1]["action_id"], REJECT_ACTION);
        assert_eq!(arr[4]["elements"][0]["value"], "7.abc");
    }
}
