//! Integration tests for **Report to Ops** (`/api/plugins/ops/*`, MCP tool
//! `ops_report_update_status`, `RoomRow::can_report`, block hydration across state/history/sync,
//! and owner-only / privacy / anti-recursion / forward-only lifecycle boundaries).
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert full HTTP/OpenAPI/block lifecycle cleanly"
)]

use opensecond_api::chat::{ChatPage, MessageBlock};
use opensecond_api::ids::{MessageId, RoomId as ApiRoomId};
use opensecond_api::ops::{
    CreateOpsReportResponse, OpsConfigResponse, OpsPreviewMismatchReason, OpsReportConflictBody,
    OpsReportListResponse, OpsReportPreviewResponse, OpsReportStatus,
    UpdateOpsReportStatusResponse,
};
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::sync::SyncResponse;
use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::ops_report::{
    OPS_REPORT_DIGEST_VERSION, OpsDigestAuthorKind, OpsReportDigestInput,
    compute_ops_excerpt_digest, compute_ops_report_digest,
};
use opensecond_db::{Database, NewSpace, OWNER_NAME};
use opensecond_server::config::AuthMode;
use serde_json::json;

use crate::common::{Call, TestApp, text};

fn digest_for(
    preview: &OpsReportPreviewResponse,
    note: Option<&str>,
    include_context: bool,
) -> String {
    let author_kind = OpsDigestAuthorKind::from_source_author_kind(&preview.source.author_kind);
    let ctx: Vec<(i64, &str)> = if include_context {
        preview
            .context
            .iter()
            .map(|c| (c.message_id.get(), c.excerpt.as_str()))
            .collect()
    } else {
        Vec::new()
    };
    compute_ops_report_digest(&OpsReportDigestInput {
        list_version: OPS_REPORT_DIGEST_VERSION,
        author_kind,
        message_id: preview.source.message_id.get(),
        message_excerpt: &preview.source.excerpt,
        note,
        include_context,
        context: &ctx,
    })
}

fn synthetic_secret() -> String {
    format!("{}{}", "sk-", "test0123456789abcdefghij")
}

async fn setup_ops_room(app: &TestApp) -> RoomId {
    let db = Database::connect(&app.url).await.unwrap();
    let ops = db
        .rooms()
        .create_owner("ops", None, app.clock_now())
        .await
        .unwrap();
    db.rooms()
        .set_lead_agent(ops.id, Some(&AgentId::MAIN))
        .await
        .unwrap();
    db.close().await.unwrap();
    ops.id
}

async fn create_space_and_room(app: &TestApp, space_name: &str, room_name: &str) -> (i64, RoomId) {
    let db = Database::connect(&app.url).await.unwrap();
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: space_name.to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let room = db
        .rooms()
        .create_owner_in_space(room_name, None, space.id, app.clock_now())
        .await
        .unwrap();
    db.close().await.unwrap();
    (space.id.get(), room.id)
}

async fn append_msg(app: &TestApp, room: RoomId, author: Author, text: &str) -> i64 {
    let db = Database::connect(&app.url).await.unwrap();
    let msg = if author == Author::Assistant {
        db.messages()
            .append_attributed(
                NewMessage {
                    room,
                    author,
                    text: text.to_owned(),
                    reply_to: None,
                },
                Some(&AgentId::MAIN),
                0,
                None,
                app.clock_now(),
            )
            .await
            .unwrap()
    } else {
        db.messages()
            .append(
                NewMessage {
                    room,
                    author,
                    text: text.to_owned(),
                    reply_to: None,
                },
                app.clock_now(),
            )
            .await
            .unwrap()
    };
    db.close().await.unwrap();
    msg.id.get()
}

fn find_receipt(
    page: &ChatPage,
    msg_id: i64,
) -> Option<&opensecond_api::ops::OpsReportReceiptBlock> {
    page.chat
        .iter()
        .find(|m| m.id.get() == msg_id)
        .and_then(|m| {
            m.blocks.iter().find_map(|b| match b {
                MessageBlock::OpsReportReceipt(r) => Some(r.as_ref()),
                _ => None,
            })
        })
}

fn find_incident(
    page: &ChatPage,
    msg_id: i64,
) -> Option<&opensecond_api::ops::IncidentReportBlock> {
    page.chat
        .iter()
        .find(|m| m.id.get() == msg_id)
        .and_then(|m| {
            m.blocks.iter().find_map(|b| match b {
                MessageBlock::IncidentReport(i) => Some(i.as_ref()),
                _ => None,
            })
        })
}

#[tokio::test]
pub(crate) async fn ops_auth_and_isolation_boundaries() {
    // 1. Report mode still enforces 401 unauthenticated across every /api/plugins/ops/* route.
    let report_app = TestApp::with_mode(AuthMode::Report).await;
    assert_eq!(
        report_app.call(Call::get(paths::OPS_CONFIG)).await.status,
        401
    );
    assert_eq!(
        report_app
            .call(Call::put(paths::OPS_CONFIG).json(&json!({ "targetRoomId": 1 })))
            .await
            .status,
        401
    );
    assert_eq!(
        report_app
            .call(Call::get(&paths::ops_report_preview(MessageId::new(1))))
            .await
            .status,
        401
    );
    assert_eq!(
        report_app.call(Call::get(paths::OPS_REPORTS)).await.status,
        401
    );
    assert_eq!(
        report_app
            .call(Call::post(paths::OPS_REPORTS).json(&json!({ "messageId": 1 })))
            .await
            .status,
        401
    );
    assert_eq!(
        report_app
            .call(
                Call::patch(&paths::ops_report_status(1))
                    .json(&json!({ "status": "investigating" }))
            )
            .await
            .status,
        401
    );

    // 2. Enforce app: execution tokens are always rejected (403) across all 6 endpoints.
    let app = TestApp::new().await;
    let exec_token = app.issue_room_token(RoomId::MAIN).await;
    let auth_header = format!("Bearer {}", exec_token.as_str());
    assert_eq!(
        app.call(Call::get(paths::OPS_CONFIG).header("authorization", &auth_header))
            .await
            .status,
        403
    );
    assert_eq!(
        app.call(
            Call::put(paths::OPS_CONFIG)
                .header("authorization", &auth_header)
                .json(&json!({ "targetRoomId": 1 }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::get(&paths::ops_report_preview(MessageId::new(1)))
                .header("authorization", &auth_header)
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(Call::get(paths::OPS_REPORTS).header("authorization", &auth_header))
            .await
            .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(paths::OPS_REPORTS)
                .header("authorization", &auth_header)
                .json(&json!({ "messageId": 1 }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::ops_report_status(1))
                .header("authorization", &auth_header)
                .json(&json!({ "status": "investigating" }))
        )
        .await
        .status,
        403
    );

    let session = app.sign_in().await;

    // 3. Before any #ops channel exists, can_report is false on /api/state and config is empty.
    let state_before: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert!(
        state_before.rooms.iter().all(|r| !r.can_report),
        "can_report must be false when no #ops channel exists"
    );
    let cfg_empty: OpsConfigResponse = app
        .call(Call::get(paths::OPS_CONFIG).token(&session))
        .await
        .read_as();
    assert!(!cfg_empty.configured);
    assert_eq!(cfg_empty.target_room_id, None);

    // Invalid target room id on PUT /config returns 400.
    assert_eq!(
        app.call(
            Call::put(paths::OPS_CONFIG)
                .token(&session)
                .json(&json!({ "targetRoomId": 99999 }))
        )
        .await
        .status,
        400
    );

    // Provision #ops and an archived room; can_report becomes true on regular rooms only.
    let ops_room = setup_ops_room(&app).await;
    let db = Database::connect(&app.url).await.unwrap();
    let archived = db
        .rooms()
        .create_owner("old-room", None, app.clock_now())
        .await
        .unwrap();
    db.rooms()
        .set_archived(archived.id, Some(app.clock_now()))
        .await
        .unwrap();
    let fam_home = app
        .state
        .family()
        .unwrap()
        .store()
        .home_room("sam", app.clock_now())
        .await
        .unwrap();
    db.close().await.unwrap();
    let fam_msg_id = append_msg(&app, fam_home.id, Author::User, "private family note").await;

    let state_after: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let main_row = state_after
        .rooms
        .iter()
        .find(|r| r.id.get() == RoomId::MAIN.get())
        .unwrap();
    assert!(
        main_row.can_report,
        "regular room should advertise canReport=true"
    );
    if let Some(arch_row) = state_after
        .rooms
        .iter()
        .find(|r| r.id.get() == archived.id.get())
    {
        assert!(
            !arch_row.can_report,
            "archived room must advertise canReport=false"
        );
    }
    if let Some(fam_row) = state_after
        .rooms
        .iter()
        .find(|r| r.id.get() == fam_home.id.get())
    {
        assert!(
            !fam_row.can_report,
            "family room must advertise canReport=false on /api/state"
        );
    }

    // Sync bootstrap must also return canReport=false for family rooms and true for regular rooms.
    let sync_boot: SyncResponse = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await
        .read_as();
    let sync_main = sync_boot
        .rooms
        .iter()
        .find(|r| r.id.get() == RoomId::MAIN.get())
        .unwrap();
    assert!(sync_main.can_report);
    let sync_fam = sync_boot
        .rooms
        .iter()
        .find(|r| r.id.get() == fam_home.id.get())
        .expect("family room row present in sync");
    assert!(
        !sync_fam.can_report,
        "family room must advertise canReport=false on /api/sync"
    );

    // Missing/empty previewDigest is rejected with 400 and clear upgrade guidance.
    let missing_digest = app
        .call(
            Call::post(paths::OPS_REPORTS)
                .token(&session)
                .json(&json!({ "messageId": 1 })),
        )
        .await;
    assert_eq!(missing_digest.status, 400);
    assert_eq!(
        missing_digest.json()["error"],
        "Update OpenSecond to send reports"
    );

    // Family room is forbidden both as target and as source.
    assert_eq!(
        app.call(
            Call::put(paths::OPS_CONFIG)
                .token(&session)
                .json(&json!({ "targetRoomId": fam_home.id.get() }))
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(Call::get(&paths::ops_report_preview(MessageId::new(fam_msg_id))).token(&session))
            .await
            .status,
        403
    );
    assert_eq!(
        app.call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": fam_msg_id,
            "previewDigest": "a".repeat(64)
        })))
        .await
        .status,
        403
    );

    // 404 on unknown messages / reports; 400 on invalid report id.
    assert_eq!(
        app.call(Call::get(&paths::ops_report_preview(MessageId::new(99999))).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": 99999,
            "previewDigest": "a".repeat(64)
        })))
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::ops_report_status(99999))
                .token(&session)
                .json(&json!({ "status": "investigating" }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::ops_report_status(0))
                .token(&session)
                .json(&json!({ "status": "investigating" }))
        )
        .await
        .status,
        400
    );

    // Note > 280 chars is rejected by API validation (400).
    let src_id = append_msg(&app, RoomId::MAIN, Author::Assistant, "something broke").await;
    let src_preview: OpsReportPreviewResponse = app
        .call(Call::get(&paths::ops_report_preview(MessageId::new(src_id))).token(&session))
        .await
        .read_as();
    assert_eq!(
        app.call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": src_id,
            "targetRoomId": ops_room.get(),
            "note": "x".repeat(281),
            "previewDigest": src_preview.preview_digest,
        })))
        .await
        .status,
        400
    );

    // Reporting an incident card message itself returns 400 (anti-recursion guard).
    let created: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": src_id,
            "targetRoomId": ops_room.get(),
            "previewDigest": src_preview.preview_digest,
            "digestVersion": src_preview.digest_version,
        })))
        .await
        .read_as();
    app.settle().await;
    assert_eq!(
        app.call(Call::get(&paths::ops_report_preview(created.report_message_id)).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": created.report_message_id.get(),
            "previewDigest": "a".repeat(64)
        })))
        .await
        .status,
        400
    );
}

#[tokio::test]
pub(crate) async fn ops_preview_digest_opt_in_context_and_cross_space_report() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    db.settings()
        .set(&OWNER_NAME, &"Alex".to_owned())
        .await
        .unwrap();
    db.close().await.unwrap();

    let session = app.sign_in().await;
    let ops_room = setup_ops_room(&app).await;

    // Configure explicit target via PUT /api/plugins/ops/config.
    let cfg: OpsConfigResponse = app
        .call(
            Call::put(paths::OPS_CONFIG)
                .token(&session)
                .json(&json!({ "targetRoomId": ops_room.get() })),
        )
        .await
        .read_as();
    assert!(cfg.configured);
    assert_eq!(cfg.target_room_id.map(ApiRoomId::get), Some(ops_room.get()));

    // Create a second Space + room with 4 preceding context messages (one holding a synthetic token).
    let (other_space_id, other_room) = create_space_and_room(&app, "Work", "release-chat").await;
    let secret = synthetic_secret();
    let _m0 = append_msg(&app, other_room, Author::User, "oldest message dropped").await;
    let _m1 = append_msg(&app, other_room, Author::User, "first context line").await;
    let _m2 = append_msg(
        &app,
        other_room,
        Author::Assistant,
        &format!("leaked {secret}"),
    )
    .await;
    let _m3 = append_msg(&app, other_room, Author::User, "trigger message").await;
    let assistant_msg_id = append_msg(
        &app,
        other_room,
        Author::Assistant,
        &format!("crash with token {secret}"),
    )
    .await;
    let owner_msg_id = append_msg(&app, other_room, Author::User, "owner follow-up note").await;

    // Preview must return exact redacted excerpt, up to 3 redacted context lines, digest, and NO runtime.account.
    let preview_answer = app
        .call(
            Call::get(&paths::ops_report_preview(MessageId::new(assistant_msg_id))).token(&session),
        )
        .await;
    assert_eq!(preview_answer.status, 200);
    let preview_json = preview_answer.json();
    assert!(
        preview_json["runtime"].get("account").is_none(),
        "runtime.account must never be emitted: {preview_json}"
    );
    let preview: OpsReportPreviewResponse = preview_answer.read_as();
    assert_eq!(preview.source.space_id, other_space_id);
    assert_eq!(preview.context.len(), 3);
    assert_eq!(preview.context_count, 3);
    assert_eq!(preview.digest_version, OPS_REPORT_DIGEST_VERSION);
    assert!(preview.runtime.is_some());
    assert!(!preview.source.excerpt.contains(&secret));
    assert!(preview.source.excerpt.contains("[secret:"));
    assert!(preview.context.iter().all(|c| !c.excerpt.contains(&secret)));
    assert_eq!(preview.preview_digest, digest_for(&preview, None, false));

    // Version mismatch returns 409 version_mismatch with redacted payload.
    let version_err = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "digestVersion": OPS_REPORT_DIGEST_VERSION + 1,
            "previewDigest": preview.preview_digest,
        })))
        .await;
    assert_eq!(version_err.status, 409);
    let version_body: OpsReportConflictBody = version_err.read_as();
    assert_eq!(version_body.code, "version_mismatch");
    assert_eq!(
        version_body.mismatch.as_ref().unwrap().reason,
        OpsPreviewMismatchReason::VersionMismatch
    );
    assert!(
        !serde_json::to_string(&version_body)
            .unwrap()
            .contains(&secret)
    );

    // Mismatched previewDigest returns 409 Conflict (message_changed) with redacted payload.
    let mismatch = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "previewDigest": "0".repeat(64),
        })))
        .await;
    assert_eq!(mismatch.status, 409);
    let mismatch_body: OpsReportConflictBody = mismatch.read_as();
    assert_eq!(mismatch_body.code, "preview_mismatch");
    assert_eq!(
        mismatch_body.mismatch.as_ref().unwrap().reason,
        OpsPreviewMismatchReason::MessageChanged
    );
    assert!(
        !serde_json::to_string(&mismatch_body)
            .unwrap()
            .contains(&secret)
    );

    // Unredacted note secret returns 409 note_redacted with redacted note and ZERO raw secret echoed.
    let raw_note = format!("saw {secret}");
    let raw_note_digest = digest_for(&preview, Some(&raw_note), false);
    let note_redacted = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "digestVersion": OPS_REPORT_DIGEST_VERSION,
            "previewDigest": raw_note_digest,
            "note": raw_note,
        })))
        .await;
    assert_eq!(note_redacted.status, 409);
    let note_body: OpsReportConflictBody = note_redacted.read_as();
    assert_eq!(note_body.code, "preview_mismatch");
    assert!(
        !serde_json::to_string(&note_body).unwrap().contains(&secret),
        "409 conflict must never echo unredacted note secret"
    );
    let note_mismatch = note_body.mismatch.unwrap();
    assert_eq!(note_mismatch.reason, OpsPreviewMismatchReason::NoteRedacted);
    let redacted_note = note_mismatch.note.clone().unwrap();
    assert!(redacted_note.contains("[secret:"));

    // Unredacted message secret (offline capture) returns 409 message_redacted with ZERO raw secret.
    let raw_msg = format!("crash with token {secret}");
    let raw_msg_digest = compute_ops_report_digest(&OpsReportDigestInput {
        list_version: OPS_REPORT_DIGEST_VERSION,
        author_kind: OpsDigestAuthorKind::Agent,
        message_id: assistant_msg_id,
        message_excerpt: &raw_msg,
        note: None,
        include_context: false,
        context: &[],
    });
    let msg_redacted = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "digestVersion": OPS_REPORT_DIGEST_VERSION,
            "previewDigest": raw_msg_digest,
        })))
        .await;
    assert_eq!(msg_redacted.status, 409);
    let msg_body: OpsReportConflictBody = msg_redacted.read_as();
    assert!(!serde_json::to_string(&msg_body).unwrap().contains(&secret));
    assert_eq!(
        msg_body.mismatch.unwrap().reason,
        OpsPreviewMismatchReason::MessageRedacted
    );

    // Matching excerptDigest with mismatched context digest returns 409 details_changed.
    let details_err = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "digestVersion": OPS_REPORT_DIGEST_VERSION,
            "previewDigest": "f".repeat(64),
            "excerptDigest": compute_ops_excerpt_digest(&preview.source.excerpt),
            "includeContext": true,
        })))
        .await;
    assert_eq!(details_err.status, 409);
    let details_body: OpsReportConflictBody = details_err.read_as();
    assert!(
        !serde_json::to_string(&details_body)
            .unwrap()
            .contains(&secret)
    );
    assert_eq!(
        details_body.mismatch.unwrap().reason,
        OpsPreviewMismatchReason::DetailsChanged
    );

    // Re-submit using the redacted note + digest returned by 409; succeeds with 200.
    // Default includeContext=false sends empty context; future clientReportedAt is clamped <= reportedAt.
    let future_at = "2099-01-01T00:00:00.000Z";
    let res_no_ctx: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "digestVersion": note_mismatch.digest_version,
            "previewDigest": note_mismatch.digest,
            "includeContext": false,
            "clientReportId": "offline-key-1",
            "clientReportedAt": future_at,
            "note": redacted_note,
            "telemetry": {
                "appVersion": "0.1.0",
                "platform": "linux",
                "networkState": "online",
                "transport": "direct"
            }
        })))
        .await
        .read_as();
    app.settle().await;
    assert!(res_no_ctx.ok);
    assert!(!res_no_ctx.already_reported);
    assert_eq!(res_no_ctx.incident.reported_by.as_deref(), Some("Alex"));
    assert!(
        res_no_ctx.incident.context.is_empty(),
        "default includeContext must be false"
    );
    assert!(
        res_no_ctx
            .incident
            .note
            .as_deref()
            .is_some_and(|n| !n.contains(&secret) && n.contains("[secret:"))
    );
    let clamped = res_no_ctx
        .incident
        .client_reported_at
        .expect("clamped timestamp kept");
    assert!(clamped.as_str() <= res_no_ctx.incident.reported_at.as_str());
    assert!(
        !app.assistant.turns().is_empty(),
        "#ops lead should wake on posted incident"
    );

    // Existing active report is checked BEFORE digest check: stale digest returns 200 alreadyReported=true.
    let stale_dup: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "previewDigest": "9".repeat(64),
        })))
        .await
        .read_as();
    assert!(stale_dup.already_reported);
    assert_eq!(stale_dup.report_id, res_no_ctx.report_id);

    // Offline retry with same clientReportId returns alreadyReported=true and identical reportId.
    let retry: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": assistant_msg_id,
            "clientReportId": "offline-key-1",
        })))
        .await
        .read_as();
    assert!(retry.already_reported);
    assert_eq!(retry.report_id, res_no_ctx.report_id);

    // Human-authored message MUST have runtime: null and real owner display name ("Alex", not "Owner").
    let owner_preview: OpsReportPreviewResponse = app
        .call(Call::get(&paths::ops_report_preview(MessageId::new(owner_msg_id))).token(&session))
        .await
        .read_as();
    assert_eq!(owner_preview.runtime, None);
    assert_eq!(owner_preview.source.author_label, "Alex");
    let owner_ctx_digest = digest_for(&owner_preview, None, true);
    let res_owner: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": owner_msg_id,
            "digestVersion": owner_preview.digest_version,
            "previewDigest": owner_ctx_digest,
            "includeContext": true,
        })))
        .await
        .read_as();
    app.settle().await;
    assert_eq!(res_owner.incident.runtime, None);
    assert_eq!(res_owner.incident.source.author_label, "Alex");
    assert_eq!(res_owner.incident.reported_by.as_deref(), Some("Alex"));
    assert_eq!(res_owner.incident.context.len(), 3);
    assert!(
        res_owner
            .incident
            .context
            .iter()
            .all(|c| !c.excerpt.contains(&secret))
    );

    // Verify receipt hydration on BOTH mine=false and mine=true across /api/history, /api/state, and /api/sync.
    let src_history: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", other_room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(
        find_receipt(&src_history, assistant_msg_id).map(|r| r.report_id),
        Some(res_no_ctx.report_id)
    );
    assert_eq!(
        find_receipt(&src_history, owner_msg_id).map(|r| r.report_id),
        Some(res_owner.report_id)
    );

    let src_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", other_room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(
        src_state
            .chat
            .iter()
            .find(|m| m.id.get() == owner_msg_id)
            .is_some_and(|m| m
                .blocks
                .iter()
                .any(|b| matches!(b, MessageBlock::OpsReportReceipt(_)))),
        "mine=true message must hydrate ops_report_receipt in /api/state"
    );

    let sync_page: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since=0&rooms={}", other_room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let sync_msgs = sync_page
        .messages_by_room
        .get(&other_room.get().to_string())
        .expect("room messages in sync response");
    for expected_id in [assistant_msg_id, owner_msg_id] {
        assert!(
            sync_msgs
                .iter()
                .find(|m| m.message.id.get() == expected_id)
                .is_some_and(|m| m
                    .message
                    .blocks
                    .iter()
                    .any(|b| matches!(b, MessageBlock::OpsReportReceipt(_)))),
            "message {expected_id} must hydrate ops_report_receipt in /api/sync"
        );
    }

    // List endpoint returns both reports, newest first.
    let listed: OpsReportListResponse = app
        .call(Call::get(paths::OPS_REPORTS).token(&session))
        .await
        .read_as();
    assert_eq!(listed.reports.len(), 2);
    assert_eq!(listed.reports[0].report_id, res_owner.report_id);
    assert_eq!(listed.reports[1].report_id, res_no_ctx.report_id);
}

#[tokio::test]
pub(crate) async fn ops_status_transitions_reopen_and_mcp_tool() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    db.settings()
        .set(&OWNER_NAME, &"Alex".to_owned())
        .await
        .unwrap();
    db.close().await.unwrap();

    let session = app.sign_in().await;
    let ops_room = setup_ops_room(&app).await;
    let msg_id = append_msg(&app, RoomId::MAIN, Author::Assistant, "retry loop stalled").await;
    let msg_preview: OpsReportPreviewResponse = app
        .call(Call::get(&paths::ops_report_preview(MessageId::new(msg_id))).token(&session))
        .await
        .read_as();

    let created: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": msg_id,
            "targetRoomId": ops_room.get(),
            "previewDigest": msg_preview.preview_digest,
            "digestVersion": msg_preview.digest_version,
        })))
        .await
        .read_as();
    app.settle().await;
    assert_eq!(created.incident.status, OpsReportStatus::Open);

    // Active report deduplicates re-posting even when digest is stale.
    let dup: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": msg_id,
            "previewDigest": "b".repeat(64),
        })))
        .await
        .read_as();
    assert!(dup.already_reported);
    assert_eq!(dup.report_id, created.report_id);

    // MCP tool is refused from a non-ops room.
    let refused = app
        .call_tool_in(
            RoomId::MAIN,
            "ops_report_update_status",
            json!({
                "reportId": created.report_id,
                "status": "investigating",
                "pickedUpBy": "ops"
            }),
        )
        .await;
    assert_eq!(refused.is_error, Some(true), "non-ops room must be refused");

    // MCP tool succeeds from #ops room and advances open -> investigating.
    let moved = app
        .call_tool_in(
            ops_room,
            "ops_report_update_status",
            json!({
                "reportId": created.report_id,
                "status": "investigating",
                "pickedUpBy": "ops"
            }),
        )
        .await;
    assert_eq!(moved.is_error, None, "{moved:?}");
    assert!(text(&moved).contains("investigating"));

    // Verify both #ops card and source receipt updated atomically.
    let src_hist_inv: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", RoomId::MAIN.get()))
                .token(&session),
        )
        .await
        .read_as();
    let ops_hist_inv: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", ops_room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(
        find_receipt(&src_hist_inv, msg_id).map(|r| (&r.status, r.picked_up_by.as_deref())),
        Some((&OpsReportStatus::Investigating, Some("ops")))
    );
    assert_eq!(
        find_incident(&ops_hist_inv, created.report_message_id.get())
            .map(|i| (&i.status, i.picked_up_by.as_deref())),
        Some((&OpsReportStatus::Investigating, Some("ops")))
    );

    // Backwards transition investigating -> open returns 409.
    assert_eq!(
        app.call(
            Call::patch(&paths::ops_report_status(created.report_id))
                .token(&session)
                .json(&json!({ "status": "open" }))
        )
        .await
        .status,
        409
    );

    // PATCH investigating -> resolved masks secrets and syncs both blocks.
    let secret = synthetic_secret();
    let resolved: UpdateOpsReportStatusResponse = app
        .call(
            Call::patch(&paths::ops_report_status(created.report_id))
                .token(&session)
                .json(&json!({
                    "status": "resolved",
                    "resolution": format!("fixed retry guard\nwith token {secret}"),
                })),
        )
        .await
        .read_as();
    assert!(resolved.ok);
    assert_eq!(resolved.status, OpsReportStatus::Resolved);
    let res_text = resolved.receipt.resolution.as_deref().unwrap();
    assert!(!res_text.contains('\n'));
    assert!(!res_text.contains(&secret));
    assert!(res_text.contains("[secret:"));
    assert!(resolved.incident.resolved_at.is_some());

    // Duplicate transition resolved -> resolved returns 409.
    assert_eq!(
        app.call(
            Call::patch(&paths::ops_report_status(created.report_id))
                .token(&session)
                .json(&json!({ "status": "resolved" }))
        )
        .await
        .status,
        409
    );

    // After resolved, POST without previousReportId returns the resolved report (alreadyReported=true).
    let still_resolved: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": msg_id,
            "previewDigest": "c".repeat(64),
        })))
        .await
        .read_as();
    assert!(still_resolved.already_reported);
    assert_eq!(still_resolved.report_id, created.report_id);
    assert_eq!(still_resolved.receipt.status, OpsReportStatus::Resolved);

    // POST with previousReportId creates a linked follow-up report and upserts the source receipt pill.
    let reopen_note = "happened again after restart";
    let reopen_digest = digest_for(&msg_preview, Some(reopen_note), false);
    let reopened: CreateOpsReportResponse = app
        .call(Call::post(paths::OPS_REPORTS).token(&session).json(&json!({
            "messageId": msg_id,
            "previousReportId": created.report_id,
            "note": reopen_note,
            "previewDigest": reopen_digest,
            "digestVersion": msg_preview.digest_version,
        })))
        .await
        .read_as();
    app.settle().await;
    assert!(!reopened.already_reported);
    assert_ne!(reopened.report_id, created.report_id);
    assert_eq!(
        reopened.incident.previous_report_id,
        Some(created.report_id)
    );
    assert_eq!(reopened.receipt.previous_report_id, Some(created.report_id));

    // App user pickup without explicit pickedUpBy fills real owner display name ("Alex").
    let app_pickup: UpdateOpsReportStatusResponse = app
        .call(
            Call::patch(&paths::ops_report_status(reopened.report_id))
                .token(&session)
                .json(&json!({ "status": "investigating" })),
        )
        .await
        .read_as();
    assert_eq!(app_pickup.incident.picked_up_by.as_deref(), Some("Alex"));
    assert_eq!(app_pickup.receipt.picked_up_by.as_deref(), Some("Alex"));

    let src_hist_reopened: ChatPage = app
        .call(
            Call::get(paths::HISTORY)
                .query(&format!("room={}", RoomId::MAIN.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(
        find_receipt(&src_hist_reopened, msg_id).map(|r| (r.report_id, r.previous_report_id)),
        Some((reopened.report_id, Some(created.report_id)))
    );
}
