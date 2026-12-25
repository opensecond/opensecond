//! The HTTP router and middleware stack wrapping [`super::AppState`].

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{MatchedPath, State};
use axum::http::{HeaderName, Method, Request, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use opensecond_api::paths;
use opensecond_core::lag::masked_path;
use opensecond_identity::Scheme;
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{
    DefaultPredicate, NotForContentType, Predicate, SizeAbove,
};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::sensitive_headers::SetSensitiveRequestHeadersLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use super::AppState;
use crate::error::ApiError;
use crate::routes;
use crate::services::health::measure;

/// The header that carries a request's id, set when the client sent none and echoed back.
const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Bodies at least this big are compressed (`zstd` or `gzip`) for a client that accepts it.
const COMPRESS_FROM: u64 = 1024;

/// The longest request id taken from a client; a longer one is replaced.
const REQUEST_ID_LIMIT: usize = 64;

/// The whole HTTP app: every route, behind the middleware every request goes through.
///
/// From the outside in: secrets in headers are kept out of logs; each request gets an id
/// (the client's `x-request-id` when it is at most 64 visible ASCII characters, else a new
/// UUID) that its log span carries and its response echoes; each response is logged with its
/// status and latency; a panicking handler answers 500; a body over 1 KiB is compressed (`zstd`
/// or `gzip`) for a client that takes it; a request that takes longer than `request_timeout`
/// answers 503 (an upload or a backup excepted); and every poll of a handler that holds a worker
/// 50 ms or more is noted for `GET /api/loop`.
pub fn router(state: AppState, request_timeout: Duration) -> Router {
    let routes = routes::router_for(&state);
    with_middleware(routes, state, request_timeout)
}

/// The scheme of a direct listener whose links point at `public_url` ([`AppState::direct_scheme`]).
pub(super) fn direct_scheme(public_url: &str) -> Scheme {
    match url::Url::parse(public_url) {
        Ok(url) if url.scheme() == "https" => Scheme::Https,
        _ => Scheme::Http,
    }
}

fn with_middleware(routes: Router<AppState>, state: AppState, request_timeout: Duration) -> Router {
    let middleware = ServiceBuilder::new()
        .layer(SetSensitiveRequestHeadersLayer::new([
            header::AUTHORIZATION,
            header::COOKIE,
            HeaderName::from_static(opensecond_api::provisioning::PROVIDER_API_TOKEN_HEADER),
        ]))
        .layer(axum::middleware::map_request(drop_unusable_request_id))
        .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(PropagateRequestIdLayer::new(REQUEST_ID))
        .layer(CatchPanicLayer::custom(panicked))
        .layer(CompressionLayer::new().compress_when(compress_when()))
        .layer(axum::middleware::from_fn_with_state(
            request_timeout,
            time_limit,
        ));
    routes
        .layer(
            ServiceBuilder::new()
                .layer(tower_http::decompression::RequestDecompressionLayer::new())
                .map_request(|req: Request<_>| req.map(Body::new)),
        )
        .layer(axum::middleware::from_fn_with_state(state.clone(), measure))
        .layer(middleware)
        .with_state(state)
}

/// When to compress an answer: when the client accepts `zstd` or `gzip` and the body is
/// [big enough](COMPRESS_FROM). tower-http's default predicate also leaves out images, gRPC and
/// event streams, so the live stream is never held back to be compressed; and a body that is gzip
/// already (the backup) or already carries `Content-Encoding` (pre-compressed state cache) is
/// never compressed twice.
fn compress_when() -> impl Predicate {
    DefaultPredicate::new()
        .and(SizeAbove::new(COMPRESS_FROM))
        .and(NotForContentType::const_new("application/gzip"))
        .and(NotForContentType::const_new("application/octet-stream"))
}

/// Drops a client's request id that is too long or not plain visible ASCII, so the server
/// makes its own: the id is logged and echoed, and a client should not choose what goes into
/// the logs.
async fn drop_unusable_request_id<B>(mut request: Request<B>) -> Request<B> {
    let usable = request.headers().get(REQUEST_ID).is_none_or(|id| {
        let id = id.as_bytes();
        !id.is_empty() && id.len() <= REQUEST_ID_LIMIT && id.iter().all(u8::is_ascii_graphic)
    });
    if !usable {
        request.headers_mut().remove(REQUEST_ID);
    }
    request
}

/// The span every request's log lines belong to. It names the route that matched (`/s/{token}`),
/// never the path as sent: a path can carry a credential (a one-time link's token), and the
/// logs are not a place for one. A path no route matched is logged with its ids and keys
/// masked ([`masked_path`]).
fn request_span<B>(request: &Request<B>) -> tracing::Span {
    let id = request
        .headers()
        .get(REQUEST_ID)
        .and_then(|id| id.to_str().ok())
        .unwrap_or("-");
    tracing::info_span!(
        "request",
        method = %request.method(),
        path = %logged_path(request),
        id,
    )
}

/// The path a request's log lines name: the matched route's template, else the masked path.
fn logged_path<B>(request: &Request<B>) -> String {
    request.extensions().get::<MatchedPath>().map_or_else(
        || masked_path(request.uri().path()),
        |matched| matched.as_str().to_owned(),
    )
}

/// The answer to a handler's panic, which is logged here.
#[expect(
    clippy::needless_pass_by_value,
    reason = "CatchPanicLayer hands the panic over by value"
)]
fn panicked(panic: Box<dyn std::any::Any + Send + 'static>) -> Response {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(not a string)");
    tracing::error!(panic = message, "request handler panicked");
    ApiError::Internal.into_response()
}

/// Answers 503 for a request that takes longer than `limit`. An upload is let run: a phone's
/// video takes minutes to arrive, and an upload that stops arriving is given up on by the
/// uploads service itself ([`crate::services::uploads::IDLE`]). So are a worker's endpoint and
/// its gate, and the few routes that wait on something slow by design ([`routes::takes_long`]:
/// a call's audio, a transcription).
async fn time_limit(State(limit): State<Duration>, request: Request<Body>, next: Next) -> Response {
    // An upload reads its body as it comes, and a backup copies the database before its
    // first byte: both take as long as the data does, so neither has the time limit. A worker's
    // tools wait by design (`ultra_wait` for its lanes, `task_ask` for the ask guard's judge),
    // and the gate asks the owner before it answers; each bounds its own wait.
    let path = request.uri().path();
    let unlimited = (request.method() == Method::POST
        && [
            paths::UPLOADS,
            paths::UPLOADS_CHUNKS,
            paths::WORKSPACE_EXPORT,
            paths::WORKSPACE_RESTORE,
        ]
        .contains(&path))
        || (request.method() == Method::GET && path == paths::BACKUP);
    if unlimited {
        return next.run(request).await;
    }
    if request.method() == Method::POST && routes::takes_long(request.uri().path()) {
        return next.run(request).await;
    }
    tokio::time::timeout(limit, next.run(request))
        .await
        .unwrap_or_else(|_| ApiError::Timeout.into_response())
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::routing::get;
    use http_body_util::BodyExt as _;
    use opensecond_db::{Database, DatabaseUrl};
    use serde_json::{Value, json};
    use tower::ServiceExt as _;

    use super::*;
    use crate::app::Dependencies;
    use crate::config::AuthMode;

    /// The middleware around two misbehaving routes.
    async fn misbehaving(dir: &tempfile::TempDir) -> Router {
        let url: DatabaseUrl = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let state = AppState::new(&db, Dependencies::default(), AuthMode::Enforce);
        #[expect(
            clippy::disallowed_methods,
            reason = "test-only routes that misbehave on purpose; they are not part of the API"
        )]
        let routes = Router::new()
            .route(
                "/slow",
                get(|| async { tokio::time::sleep(Duration::from_secs(60)).await }),
            )
            .route("/panic", get(|| async { panic!("a handler bug") }));
        with_middleware(routes, state, Duration::from_secs(1))
    }

    async fn answer(app: Router, path: &str) -> (StatusCode, Value) {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn a_slow_request_is_answered_with_503() {
        let dir = tempfile::tempdir().unwrap();
        let app = misbehaving(&dir).await;
        // Paused only now: opening the database waits on real I/O.
        tokio::time::pause();
        let (status, body) = answer(app, "/slow").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body,
            json!({ "error": "The server took too long to answer. Try again." })
        );
    }

    #[tokio::test]
    async fn a_panicking_handler_is_answered_with_500() {
        let dir = tempfile::tempdir().unwrap();
        let (status, body) = answer(misbehaving(&dir).await, "/panic").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body,
            json!({ "error": "Something went wrong on the server." })
        );
    }
}
