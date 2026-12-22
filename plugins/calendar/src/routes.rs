//! `GET /api/calendar?from=&to=`: the owner's calendar for the app's Day, Week and Month.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::calendar::{CalendarPage, CalendarQuery};
use opensecond_api::error::ErrorBody;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::CalendarPluginState;
use crate::service::CalendarViewError;

/// The range as read: leniently, so a missing day is the range's refusal with its words (the
/// contract's typed form is [`CalendarQuery`]).
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub(crate) struct RangeQuery {
    /// The first day.
    #[serde(default)]
    from: Option<String>,
    /// The last day.
    #[serde(default)]
    to: Option<String>,
}

/// The events of `from..=to` (at most 62 days) and what there is to work on, each on its day;
/// `note` says when the Mac didn't answer and the events are what was last seen.
#[utoipa::path(
    get,
    path = "/api/calendar",
    tag = "calendar",
    security(("bearer" = [])),
    params(CalendarQuery),
    responses(
        (status = 200, description = "The days' events and items", body = CalendarPage),
        (
            status = 400,
            description = "`from` and `to` aren't two days in order, or are over 62 days apart",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn calendar(
    State(state): State<CalendarPluginState>,
    query: Result<Query<RangeQuery>, QueryRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("calendar plugin route called before service binding");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody::new("Something went wrong on the server.")),
        )
            .into_response();
    };
    let query = query.map_or_default(|Query(query)| query);
    let from = query.from.unwrap_or_default();
    let to = query.to.unwrap_or_default();
    match service.view(&from, &to).await {
        Ok(view) => Json(view).into_response(),
        Err(CalendarViewError::Range(error)) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(error.to_string())),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "the calendar could not be read");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorBody::new("Something went wrong on the server.")),
            )
                .into_response()
        }
    }
}

pub(crate) fn router(state: CalendarPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(calendar))
        .with_state(state)
}
