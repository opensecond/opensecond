//! Pure, zero-I/O domain rules for **Report to Ops** incident capture, redaction,
//! privacy boundary enforcement, status transitions, preview digests, and Markdown formatting.

use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

use crate::guard::key_mask::mask as mask_secrets;

/// Maximum Unicode scalar values preserved in a user-supplied incident note.
pub const MAX_REPORT_NOTE_LEN: usize = 1_000;

/// Maximum Unicode scalar values preserved in a resolution summary.
pub const MAX_RESOLUTION_LEN: usize = 280;

/// Maximum Unicode scalar values preserved in the reported message excerpt.
pub const MAX_REPORT_EXCERPT_CHARS: usize = 2_000;

/// Maximum number of preceding context messages captured from the source room.
pub const MAX_CONTEXT_MESSAGES: usize = 3;

/// Maximum Unicode scalar values preserved per preceding context message excerpt.
pub const MAX_CONTEXT_EXCERPT_CHARS: usize = 400;

/// Maximum Unicode scalar values preserved per client telemetry field.
pub const MAX_TELEMETRY_FIELD_LEN: usize = 64;

/// Why a message may not be reported to the Ops channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReportBoundaryViolation {
    /// Reporting across Spaces requires an authenticated workspace owner device session.
    #[error("Only an authenticated owner device can report messages to Ops.")]
    OwnerRequired,
    /// Off-the-record Dark Room content is isolated and never reportable.
    #[error("Messages from the off-the-record room cannot be reported to Ops.")]
    DarkRoomForbidden,
    /// Family member rooms are private to that member and cannot be copied into Ops.
    #[error("Messages from a family room cannot be reported to Ops.")]
    FamilyRoomForbidden,
    /// Reporting an existing incident card would recurse indefinitely.
    #[error("An Ops incident card cannot be reported again.")]
    RecursiveIncidentCard,
}

/// Why an incident status transition is rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Cannot transition incident report from '{from}' to '{to}'.")]
pub struct StatusTransitionError {
    /// Current stored status.
    pub from: String,
    /// Requested next status.
    pub to: String,
}

/// Evaluates whether a caller is permitted to report a source message to Ops.
///
/// # Errors
///
/// Returns [`ReportBoundaryViolation`] when any isolation or anti-recursion invariant fails.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "pure boundary predicate checks four independent isolation flags"
)]
pub fn validate_report_boundary(
    is_owner_device: bool,
    is_dark_room: bool,
    is_family_room: bool,
    source_has_incident_block: bool,
) -> Result<(), ReportBoundaryViolation> {
    if !is_owner_device {
        return Err(ReportBoundaryViolation::OwnerRequired);
    }
    if is_dark_room {
        return Err(ReportBoundaryViolation::DarkRoomForbidden);
    }
    if is_family_room {
        return Err(ReportBoundaryViolation::FamilyRoomForbidden);
    }
    if source_has_incident_block {
        return Err(ReportBoundaryViolation::RecursiveIncidentCard);
    }
    Ok(())
}

/// Enforces strictly forward-only incident lifecycle transitions:
/// `open -> investigating`, `open -> resolved`, `investigating -> resolved`.
///
/// # Errors
///
/// Returns [`StatusTransitionError`] on backwards, same-status, or unknown transitions.
pub fn validate_status_transition(current: &str, next: &str) -> Result<(), StatusTransitionError> {
    let allowed = matches!(
        (current, next),
        ("open", "investigating" | "resolved") | ("investigating", "resolved")
    );
    if allowed {
        Ok(())
    } else {
        Err(StatusTransitionError {
            from: current.to_owned(),
            to: next.to_owned(),
        })
    }
}

/// Clamps a client-supplied tap timestamp so values in the future never exceed `server_now`.
#[must_use]
pub fn clamp_client_reported_at(
    client_at: Option<jiff::Timestamp>,
    server_now: jiff::Timestamp,
) -> Option<jiff::Timestamp> {
    client_at.map(|ts| if ts > server_now { server_now } else { ts })
}

/// Truncates `raw` after masking secret tokens, capping at `max_chars` Unicode scalar values.
///
/// Appends `…` when truncated.
#[must_use]
pub fn truncate_excerpt(raw: &str, max_chars: usize) -> String {
    let masked = mask_secrets(raw.trim(), &[], None);
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = masked.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let kept = head
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect::<String>();
        let trimmed = kept.trim_end();
        format!("{trimmed}…")
    } else {
        head
    }
}

/// Normalizes an optional owner note: trims whitespace, masks secret tokens, and caps length.
///
/// Returns `None` when absent or blank after trimming.
#[must_use]
pub fn sanitize_note(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_excerpt(trimmed, MAX_REPORT_NOTE_LEN))
}

/// Normalizes an optional one-line resolution note: removes control/line-break characters,
/// masks secrets, and caps at [`MAX_RESOLUTION_LEN`] Unicode scalar values.
#[must_use]
pub fn sanitize_resolution(raw: Option<&str>) -> Option<String> {
    let filtered: String = raw?
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(truncate_excerpt(&collapsed, MAX_RESOLUTION_LEN))
}

/// Normalizes an optional client telemetry string: trims, strips control/line-break characters,
/// masks secrets, and caps at [`MAX_TELEMETRY_FIELD_LEN`] Unicode scalar values.
#[must_use]
pub fn sanitize_telemetry_field(raw: Option<&str>) -> Option<String> {
    let filtered: String = raw?
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
        .collect();
    let trimmed = filtered.trim();
    if trimmed.is_empty() {
        return None;
    }
    let masked = mask_secrets(trimmed, &[], None);
    let capped: String = masked.chars().take(MAX_TELEMETRY_FIELD_LEN).collect();
    let out = capped.trim();
    (!out.is_empty()).then(|| out.to_owned())
}

/// Computes the deterministic lowercase hex SHA-256 digest binding a previewed redacted payload
/// to its subsequent `POST /api/plugins/ops/reports` submission.
#[must_use]
pub fn compute_preview_digest(
    excerpt: &str,
    runtime_json: &str,
    linked_json: &str,
    context_excerpts: &[(i64, &str)],
) -> String {
    let mut hasher = Sha256::new();
    let feed = |h: &mut Sha256, tag: &str, val: &str| {
        h.update(tag.as_bytes());
        h.update(b":");
        h.update((val.len() as u64).to_be_bytes());
        h.update(b":");
        h.update(val.as_bytes());
        h.update(b"\n");
    };
    feed(&mut hasher, "excerpt", excerpt);
    feed(&mut hasher, "runtime", runtime_json);
    feed(&mut hasher, "linked", linked_json);
    hasher.update(b"context_len:");
    hasher.update((context_excerpts.len() as u64).to_be_bytes());
    hasher.update(b"\n");
    for (id, body) in context_excerpts {
        hasher.update(id.to_be_bytes());
        hasher.update(b":");
        feed(&mut hasher, "ctx", body);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "writing hex digits into an in-memory String is infallible"
        )]
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Preceding same-room context message included in fallback incident Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsContextLineInput {
    /// Source message id.
    pub message_id: i64,
    /// Display author label (`"Owner"`, agent name, etc.).
    pub author_label: String,
    /// Message text (masked and truncated during formatting).
    pub text: String,
}

/// Pure input describing one incident formatted as scannable fallback Markdown for `#ops`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsIncidentMarkdownInput {
    /// Monotonic Ops report identifier.
    pub report_id: i64,
    /// Optional owner note attached when reporting.
    pub note: Option<String>,
    /// Source Space display name.
    pub space_name: String,
    /// Source Space id.
    pub space_id: i64,
    /// Source room display name.
    pub room_name: String,
    /// Source room id.
    pub room_id: i64,
    /// Reported message id.
    pub message_id: i64,
    /// Deep link back to the reported message.
    pub deep_link: String,
    /// Author display label of the reported message.
    pub author_label: String,
    /// Author agent id when authored by an agent.
    pub author_agent_id: Option<String>,
    /// Reported message timestamp text.
    pub message_at: String,
    /// Reported message text (masked and truncated during formatting).
    pub excerpt: String,
    /// Execution run id, when linked.
    pub run_id: Option<i64>,
    /// Runtime session id, when linked.
    pub session_id: Option<String>,
    /// Active model identifier, when known.
    pub model: Option<String>,
    /// Active driver/runtime kind, when known.
    pub driver: Option<String>,
    /// Machine/runner name, when known.
    pub machine: Option<String>,
    /// Linked task key (e.g. `TASK-42`), when linked.
    pub task_key: Option<String>,
    /// Linked task title, when linked.
    pub task_title: Option<String>,
    /// Client app version, when supplied.
    pub app_version: Option<String>,
    /// Client platform, when supplied.
    pub platform: Option<String>,
    /// Client network state, when supplied.
    pub network_state: Option<String>,
    /// Client transport (`direct`, `relay`, etc.), when supplied.
    pub transport: Option<String>,
    /// Preceding same-room context messages (oldest first; empty when not opted in).
    pub context: Vec<OpsContextLineInput>,
}

/// Formats a scannable, secret-masked Markdown summary for older clients and the `Ops` agent.
#[must_use]
#[expect(
    clippy::let_underscore_must_use,
    clippy::too_many_lines,
    reason = "writing to an in-memory String is infallible and formats all incident sections sequentially"
)]
pub fn format_ops_incident_markdown(input: &OpsIncidentMarkdownInput) -> String {
    let mut out = String::new();
    let space_name = mask_secrets(input.space_name.trim(), &[], None);
    let room_name = mask_secrets(input.room_name.trim(), &[], None);
    let author_label = mask_secrets(input.author_label.trim(), &[], None);

    let _ = writeln!(
        out,
        "**Incident #{}** · `{}` (space `{}`) › `#{}`, msg `{}`",
        input.report_id, space_name, input.space_id, room_name, input.message_id
    );
    let _ = writeln!(out, "[Jump to source]({})", input.deep_link.trim());

    if let Some(note) = sanitize_note(input.note.as_deref()) {
        out.push_str("\n**Note:** ");
        out.push_str(&note);
        out.push('\n');
    }

    let excerpt = truncate_excerpt(&input.excerpt, MAX_REPORT_EXCERPT_CHARS);
    let _ = writeln!(
        out,
        "\n**Reported message** ({author_label}, `{}`):",
        input.message_at.trim()
    );
    if excerpt.is_empty() {
        out.push_str("> _(empty message)_\n");
    } else {
        for line in excerpt.lines() {
            out.push_str("> ");
            out.push_str(line);
            out.push('\n');
        }
    }

    let mut runtime_parts = Vec::new();
    if let Some(agent) = input
        .author_agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        runtime_parts.push(format!("agent `{}`", mask_secrets(agent, &[], None)));
    }
    if let Some(run_id) = input.run_id {
        runtime_parts.push(format!("run `{run_id}`"));
    }
    if let Some(session_id) = input
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        runtime_parts.push(format!("session `{}`", mask_secrets(session_id, &[], None)));
    }
    if let Some(model) = input
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        runtime_parts.push(format!("model `{}`", mask_secrets(model, &[], None)));
    }
    if let Some(driver) = input
        .driver
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        runtime_parts.push(format!("driver `{}`", mask_secrets(driver, &[], None)));
    }
    if let Some(machine) = input
        .machine
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        runtime_parts.push(format!("machine `{}`", mask_secrets(machine, &[], None)));
    }
    if !runtime_parts.is_empty() {
        out.push_str("\n**Runtime:** ");
        out.push_str(&runtime_parts.join(" · "));
        out.push('\n');
    }

    if input.task_key.is_some() || input.task_title.is_some() {
        let key = input
            .task_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| mask_secrets(s, &[], None));
        let title = input
            .task_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_excerpt(s, 140));
        out.push_str("**Linked work:** ");
        match (key, title) {
            (Some(k), Some(t)) => {
                let _ = write!(out, "`{k}` — {t}");
            }
            (Some(k), None) => {
                let _ = write!(out, "`{k}`");
            }
            (None, Some(t)) => out.push_str(&t),
            (None, None) => {}
        }
        out.push('\n');
    }

    let mut client_parts = Vec::new();
    if let Some(v) = sanitize_telemetry_field(input.app_version.as_deref()) {
        client_parts.push(format!("app `{v}`"));
    }
    if let Some(p) = sanitize_telemetry_field(input.platform.as_deref()) {
        client_parts.push(format!("platform `{p}`"));
    }
    if let Some(n) = sanitize_telemetry_field(input.network_state.as_deref()) {
        client_parts.push(format!("network `{n}`"));
    }
    if let Some(t) = sanitize_telemetry_field(input.transport.as_deref()) {
        client_parts.push(format!("transport `{t}`"));
    }
    if !client_parts.is_empty() {
        out.push_str("**Client:** ");
        out.push_str(&client_parts.join(" · "));
        out.push('\n');
    }

    if !input.context.is_empty() {
        out.push_str("\n**Preceding context:**\n");
        for ctx in input.context.iter().take(MAX_CONTEXT_MESSAGES) {
            let who = mask_secrets(ctx.author_label.trim(), &[], None);
            let body =
                truncate_excerpt(&ctx.text, MAX_CONTEXT_EXCERPT_CHARS).replace(['\r', '\n'], " ");
            let _ = writeln!(out, "- `{}` {who}: {body}", ctx.message_id);
        }
    }

    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_validation_fails_closed_in_order() {
        assert_eq!(
            validate_report_boundary(false, false, false, false),
            Err(ReportBoundaryViolation::OwnerRequired)
        );
        assert_eq!(
            validate_report_boundary(true, true, false, false),
            Err(ReportBoundaryViolation::DarkRoomForbidden)
        );
        assert_eq!(
            validate_report_boundary(true, false, true, false),
            Err(ReportBoundaryViolation::FamilyRoomForbidden)
        );
        assert_eq!(
            validate_report_boundary(true, false, false, true),
            Err(ReportBoundaryViolation::RecursiveIncidentCard)
        );
        assert_eq!(validate_report_boundary(true, false, false, false), Ok(()));
    }

    #[test]
    fn status_transitions_are_strictly_forward_only() {
        assert!(validate_status_transition("open", "investigating").is_ok());
        assert!(validate_status_transition("open", "resolved").is_ok());
        assert!(validate_status_transition("investigating", "resolved").is_ok());

        for (from, to) in [
            ("open", "open"),
            ("investigating", "open"),
            ("investigating", "investigating"),
            ("resolved", "open"),
            ("resolved", "investigating"),
            ("resolved", "resolved"),
            ("open", "unknown"),
        ] {
            assert!(
                validate_status_transition(from, to).is_err(),
                "expected {from} -> {to} to fail"
            );
        }
    }

    #[test]
    fn clamp_client_reported_at_caps_future_timestamps() {
        let now = jiff::Timestamp::from_second(1_800_000_000).unwrap();
        let past = jiff::Timestamp::from_second(1_799_999_000).unwrap();
        let future = jiff::Timestamp::from_second(1_800_005_000).unwrap();

        assert_eq!(clamp_client_reported_at(None, now), None);
        assert_eq!(clamp_client_reported_at(Some(past), now), Some(past));
        assert_eq!(clamp_client_reported_at(Some(future), now), Some(now));
    }

    #[test]
    fn sanitize_resolution_flattens_masks_and_caps() {
        let secret = format!("{}_{}", "ghp", "123456789012345678901234567890123456");
        let res = sanitize_resolution(Some(&format!("  fixed\nline   with {secret}  "))).unwrap();
        assert!(!res.contains('\n'));
        assert!(!res.contains(&secret));
        assert!(res.contains("[secret:"));
        assert_eq!(sanitize_resolution(Some("  \n\t  ")), None);
        let long = sanitize_resolution(Some(&"x".repeat(400))).unwrap();
        assert_eq!(long.chars().count(), MAX_RESOLUTION_LEN);
    }

    #[test]
    fn preview_digest_is_deterministic_and_sensitive_to_changes() {
        let d1 = compute_preview_digest("hello", "{}", "null", &[(1, "prev")]);
        let d2 = compute_preview_digest("hello", "{}", "null", &[(1, "prev")]);
        let d3 = compute_preview_digest("hello!", "{}", "null", &[(1, "prev")]);
        let d4 = compute_preview_digest("hello", "{}", "null", &[(2, "prev")]);
        assert_eq!(d1.len(), 64);
        assert_eq!(d1, d2);
        assert_ne!(d1, d3);
        assert_ne!(d1, d4);
    }

    #[test]
    fn sanitize_and_truncate_mask_secrets_and_respect_unicode_boundaries() {
        let token = "sk-ant-api03-1234567890abcdefghijklmnop";
        let note = sanitize_note(Some(&format!("  failed with {token}  "))).unwrap();
        assert!(!note.contains(token));
        assert!(note.contains("[secret:"));
        assert_eq!(sanitize_note(Some("   \n\t  ")), None);

        let emoji_text = "✨".repeat(10);
        let truncated = truncate_excerpt(&emoji_text, 5);
        assert_eq!(truncated.chars().count(), 5);
        assert!(truncated.ends_with('…'));

        let telemetry = sanitize_telemetry_field(Some("  ios\n1.2.3\tbeta  ")).unwrap();
        assert_eq!(telemetry, "ios1.2.3beta");
        assert_eq!(sanitize_telemetry_field(Some("   ")), None);
        let long_tel = sanitize_telemetry_field(Some(&"a".repeat(120))).unwrap();
        assert_eq!(long_tel.chars().count(), MAX_TELEMETRY_FIELD_LEN);
    }

    #[test]
    fn markdown_formats_all_sections_and_masks_tokens() {
        let secret = format!("{}_{}", "ghp", "123456789012345678901234567890123456");
        let md = format_ops_incident_markdown(&OpsIncidentMarkdownInput {
            report_id: 7,
            note: Some(format!("happened after switch {secret}")),
            space_name: "Workspace".to_owned(),
            space_id: 2,
            room_name: "general".to_owned(),
            room_id: 14,
            message_id: 900,
            deep_link: "opensecond://room/14?message=900".to_owned(),
            author_label: "Lead".to_owned(),
            author_agent_id: Some("lead".to_owned()),
            message_at: "2026-12-24T19:00:00.000Z".to_owned(),
            excerpt: format!("line 1\nline 2 {secret}"),
            run_id: Some(42),
            session_id: Some("sess-1".to_owned()),
            model: Some("test-model".to_owned()),
            driver: Some("acp".to_owned()),
            machine: Some("runner".to_owned()),
            task_key: Some("TASK-12".to_owned()),
            task_title: Some("Fix reconnect loop".to_owned()),
            app_version: Some("0.1.0".to_owned()),
            platform: Some("darwin".to_owned()),
            network_state: Some("online".to_owned()),
            transport: Some("direct".to_owned()),
            context: vec![
                OpsContextLineInput {
                    message_id: 897,
                    author_label: "Owner".to_owned(),
                    text: "first".to_owned(),
                },
                OpsContextLineInput {
                    message_id: 898,
                    author_label: "Lead".to_owned(),
                    text: "second".to_owned(),
                },
                OpsContextLineInput {
                    message_id: 899,
                    author_label: "Owner".to_owned(),
                    text: format!("third {secret}"),
                },
                OpsContextLineInput {
                    message_id: 900,
                    author_label: "Lead".to_owned(),
                    text: "should be dropped by cap".to_owned(),
                },
            ],
        });
        assert!(md.contains("**Incident #7**"));
        assert!(md.contains("opensecond://room/14?message=900"));
        assert!(md.contains("**Note:**"));
        assert!(md.contains("model `test-model`"));
        assert!(md.contains("driver `acp`"));
        assert!(md.contains("`TASK-12` — Fix reconnect loop"));
        assert!(md.contains("transport `direct`"));
        assert!(!md.contains("account"));
        assert!(!md.contains(&secret));
        assert!(!md.contains("should be dropped by cap"));
    }
}
