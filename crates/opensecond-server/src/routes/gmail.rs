//! `GET /gmail/callback`: where Google sends the owner's browser back when the server's own
//! Google client signs an account in (the address that client was always registered with). It
//! is the auth broker's callback under its old name: the flow's one-time `state` is the key, so
//! it needs no session.

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::connections::OAuthCallbackQuery;

use crate::app::AppState;

/// Google's way back with the code, for the server's own Google client.
#[utoipa::path(
    get,
    path = "/gmail/callback",
    tag = "messaging",
    params(OAuthCallbackQuery),
    responses(
        (status = 200, description = "Signed in: the tokens are sealed in the vault", body = String, content_type = "text/html"),
        (status = 400, description = "Nothing was saved: Google refused, or the flow waited too long", body = String, content_type = "text/html"),
        (status = 404, description = "No sign-in this server started has that state", body = String, content_type = "text/html"),
        (status = 502, description = "Google's token endpoint refused the code", body = String, content_type = "text/html"),
    )
)]
pub(super) async fn callback(
    State(app): State<AppState>,
    query: Result<Query<OAuthCallbackQuery>, QueryRejection>,
) -> Response {
    let query = query.map_or_default(|Query(q)| q);
    super::connections::callback_page(&app, &query).await
}

/// A page: `body` in the pages' frame, never cached, never sent on as a referrer.
pub(super) fn html(status: u16, body: &str) -> Response {
    let page = format!(
        "<!doctype html><meta name=viewport content=\"width=device-width\"><title>OpenSecond</title>\
         <body style=\"font:17px system-ui,-apple-system,sans-serif;max-width:520px;\
         margin:40px auto;padding:0 16px;text-align:center\">{body}"
    );
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, page).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}
