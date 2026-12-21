//! `POST /api/devices`: where the server pushes a phone's alerts; `POST` and `DELETE
//! /api/push/live-activity`: where it pushes an iPhone's live activities.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::live_activity::{LiveActivityQuery, LiveActivityRegistration};
use opensecond_api::push::PushRegistration;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, MaybeSignedIn, Valid};
use crate::services::push::PushError;
use crate::services::push::live_activity::LiveActivityPushError;

/// Keeps a signed-in phone's push address: an iPhone's APNs device token (with its service), or
/// an Android phone's FCM registration token. The same token again updates it.
///
/// Signing the phone out forgets it. A session is needed in either auth mode: report mode's
/// pass for a request without one would let anyone who reaches the server have the replies
/// pushed to them.
#[utoipa::path(
    post,
    path = "/api/devices",
    tag = "push",
    security(("bearer" = [])),
    request_body = PushRegistration,
    responses(
        (status = 200, description = "Kept: the phone gets the alerts", body = OkReply),
        (
            status = 400,
            description = "Not a push token (`not a device token`, `not an FCM registration \
                token`), or a body the route refuses",
            body = ErrorBody
        ),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (
            status = 401,
            description = "There is no session (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn register(
    State(app): State<AppState>,
    MaybeSignedIn(device): MaybeSignedIn,
    body: Result<Valid<PushRegistration>, Invalid>,
) -> Response {
    let Some(device) = device else {
        return ApiError::SignInRequired.into_response();
    };
    let registration = match body {
        Ok(Valid(registration)) => registration,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    match app.push().register(&registration, device).await {
        Ok(()) => {
            app.notify_onboarding_changed().await;
            Json(OkReply::OK).into_response()
        }
        Err(PushError::Token(refusal)) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(refusal.to_string())),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "could not keep a push address");
            ApiError::Internal.into_response()
        }
    }
}

/// Keeps one of an iPhone's live activity tokens: the one that starts activities on it, or the
/// one that updates the activity it names, in place of the one before.
///
/// Signing the phone out forgets them. A session is needed in either auth mode, as for
/// `POST /api/devices`.
#[utoipa::path(
    post,
    path = "/api/push/live-activity",
    tag = "push",
    security(("bearer" = [])),
    request_body = LiveActivityRegistration,
    responses(
        (status = 200, description = "Kept: the phone gets the activity's pushes", body = OkReply),
        (
            status = 400,
            description = "Not a token (`not a live activity token`) or key (`not an activity \
                key`), or a body the route refuses",
            body = ErrorBody
        ),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (
            status = 401,
            description = "There is no session (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn register_live_activity(
    State(app): State<AppState>,
    MaybeSignedIn(device): MaybeSignedIn,
    body: Result<Valid<LiveActivityRegistration>, Invalid>,
) -> Response {
    let Some(device) = device else {
        return ApiError::SignInRequired.into_response();
    };
    match body {
        Ok(Valid(registration)) => {
            live_activity_reply(app.live_activities().register(&registration, device).await)
        }
        Err(invalid) => ApiError::from(invalid).into_response(),
    }
}

/// Forgets an activity the iPhone no longer shows (the server doesn't start it there again while
/// its work goes on), or, without a key, every live activity token of the iPhone.
#[utoipa::path(
    delete,
    path = "/api/push/live-activity",
    tag = "push",
    security(("bearer" = [])),
    params(LiveActivityQuery),
    responses(
        (status = 200, description = "Forgotten, or not known", body = OkReply),
        (status = 400, description = "Not an activity key", body = ErrorBody),
        (
            status = 401,
            description = "There is no session (in either auth mode)",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn remove_live_activity(
    State(app): State<AppState>,
    MaybeSignedIn(device): MaybeSignedIn,
    query: Result<Query<LiveActivityQuery>, QueryRejection>,
) -> Response {
    let Some(device) = device else {
        return ApiError::SignInRequired.into_response();
    };
    match query {
        Ok(Query(query)) => live_activity_reply(
            app.live_activities()
                .remove(query.activity_key.as_deref(), device)
                .await,
        ),
        Err(refused) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(refused.body_text())),
        )
            .into_response(),
    }
}

fn live_activity_reply(done: Result<(), LiveActivityPushError>) -> Response {
    match done {
        Ok(()) => Json(OkReply::OK).into_response(),
        Err(LiveActivityPushError::Refused(refusal)) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(refusal.to_string())),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "could not keep a live activity token");
            ApiError::Internal.into_response()
        }
    }
}
