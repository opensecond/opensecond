//! The test harness: a fresh app over its own database, with a clock the test moves and an
//! assistant the test scripts; requests through the router, checked against the `OpenAPI`
//! document.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_core::pairing::PairingRefusal;
use opensecond_core::session::Session;
use opensecond_core::{DeviceDetails, ManualClock, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::services::dark::DarkModels;
use opensecond_server::services::pairing::PairingError;
use opensecond_server::services::push::PushSenders;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use opensecond_server::services::tasks::{TaskWorkers, Thumbnailer};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::watch;
use tower::ServiceExt as _;

use crate::fake_browser::{FakeBrowser, FakeDesk};
use crate::fake_coding_app::FakeCodingApp;
use crate::fake_family::FakeFamily;
use crate::fake_mac::FakeMac;
use crate::fake_model::FakeModel;
use crate::fake_personal::Fakes;
use crate::fake_runner::FakeRunner;
use crate::fake_workers::FakeWorkers;

/// Every (method, path, status) a request sent through a `TestApp` got, in this process.
static STATUSES_GOT: Mutex<BTreeSet<(String, String, u16)>> = Mutex::new(BTreeSet::new());

/// What requests in this process got so far: (method, path, status).
pub(crate) fn statuses_got() -> BTreeSet<(String, String, u16)> {
    STATUSES_GOT.lock().unwrap().clone()
}

/// Notes a status a request over a real socket got (a WebSocket upgrade's), for the check that
/// every status the document lists is one a test gets.
pub(crate) fn note_status(method: &str, path: &str, status: u16) {
    STATUSES_GOT
        .lock()
        .unwrap()
        .insert((method.to_owned(), path.to_owned(), status));
}

/// A reqwest client for plain `http://` on loopback. The server's reqwest has no default
/// crypto provider (it is given ring's, ready-made), so the tests give theirs the same way.
pub(crate) fn http_client() -> reqwest::Client {
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .build()
        .unwrap()
}
/// Makes an app's assistant over its database and clock, given the app's own directory.
type AgentMaker<'a> =
    Box<dyn FnOnce(&Database, Arc<ManualClock>, &std::path::Path) -> Arc<dyn Assistant> + 'a>;

/// Changes an app's dependencies, given the default ones and the app's own directory.
type Change<'a> = Box<dyn FnOnce(Dependencies, &std::path::Path) -> Dependencies + 'a>;

/// How long a test request may take before the app answers 503: well above any route's real
/// time, so a machine busy with other builds doesn't turn a slow answer into a failure (the
/// limit itself is tested in the app's unit tests, with a limit of its own).
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// A workers' area that only notes which tasks it was asked to start and stop.
#[derive(Debug, Default)]
pub(crate) struct FakeTaskWorkers {
    /// The tasks a worker was started on, in order.
    pub(crate) started: Mutex<Vec<i64>>,
    /// The tasks whose worker was stopped, in order.
    pub(crate) stopped: Mutex<Vec<i64>>,
    /// The worker units that no longer run: every other one runs, on the account `a-1`.
    pub(crate) gone: Mutex<Vec<String>>,
}

impl TaskWorkers for FakeTaskWorkers {
    fn start(&self, task: opensecond_core::task::TaskId) -> BoxFuture<'_, Result<(), String>> {
        self.started.lock().unwrap().push(task.get());
        Box::pin(async { Ok(()) })
    }

    fn stop(&self, task: opensecond_core::task::TaskId) -> BoxFuture<'_, Result<(), String>> {
        self.stopped.lock().unwrap().push(task.get());
        Box::pin(async { Ok(()) })
    }

    fn working(
        &self,
        _task: opensecond_core::task::TaskId,
        unit: &str,
    ) -> Option<opensecond_server::services::tasks::WorkerNow> {
        (!self.gone.lock().unwrap().iter().any(|gone| gone == unit)).then(|| {
            opensecond_server::services::tasks::WorkerNow {
                account: Some("a-1".to_owned()),
            }
        })
    }
}

/// A thumbnailer that writes a few bytes where the thumbnail goes, instead of running ffmpeg.
#[derive(Debug)]
pub(crate) struct FakeThumbs;

impl Thumbnailer for FakeThumbs {
    fn make<'a>(
        &'a self,
        _: &'a std::path::Path,
        dest: &'a std::path::Path,
        _: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { std::fs::write(dest, b"jpeg").map_err(|e| e.to_string()) })
    }
}

/// The token and key files a test app is configured with, in its own directory.
pub(crate) const PRIVATE_FILES: [&str; 3] =
    ["runner-tokens", "coding-app-tokens", "mac-helper-token"];

/// Closes a `TestApp`'s SQLite connection pools on drop so tests running under low file-descriptor
/// limits (`ulimit -n 1024`) do not accumulate open WAL connections across `AppState` cycles.
struct CloseDbOnDrop(Option<Database>);

impl Drop for CloseDbOnDrop {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "best-effort SQLite pool shutdown during TestApp drop"
    )]
    fn drop(&mut self) {
        static CLEANUP_RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        let Some(db) = self.0.take() else {
            return;
        };
        let rt = CLEANUP_RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("test-db-close")
                .enable_all()
                .build()
                .expect("test cleanup runtime builds")
        });
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        rt.spawn(async move {
            let _ = db.close().await;
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}

/// The app over a fresh database in its own directory, deleted when this is dropped. Its home
/// (where a task's files may come from, and files sent to a runner) is `home` in that
/// directory, its thumbnails are [`FakeThumbs`]' and the tasks' workers [`FakeTaskWorkers`]'.
pub(crate) struct TestApp {
    /// The clock every service reads; tests move it.
    pub(crate) clock: Arc<ManualClock>,
    /// The services, as handlers see them.
    pub(crate) state: AppState,
    /// The database's file, for a second connection or a URL.
    pub(crate) url: DatabaseUrl,
    /// The assistant the app answers with.
    pub(crate) assistant: Arc<Scripted>,
    /// The Mac helper the app reaches.
    pub(crate) mac: Arc<FakeMac>,
    /// The coding-thread app the server follows.
    pub(crate) coding_app: Arc<FakeCodingApp>,
    /// The workers' area the tasks start and stop workers in.
    pub(crate) task_workers: Arc<FakeTaskWorkers>,
    /// The runners the server reaches.
    pub(crate) runners: Arc<FakeRunner>,
    /// The assistant's workers and background tasks.
    pub(crate) workers: Arc<FakeWorkers>,
    root: std::path::PathBuf,
    /// The browser the assistant drives.
    pub(crate) browser: Arc<FakeBrowser>,
    /// The tasks, as the browser and the Mac tools reach them.
    pub(crate) desk: Arc<FakeDesk>,
    /// The off-the-record room's cloud model.
    pub(crate) dark_cloud: Arc<FakeModel>,
    /// The off-the-record room's local model, tried first.
    pub(crate) dark_local: Arc<FakeModel>,
    /// Closes the SQLite pools before `folder` deletes the database directory.
    _close_db: CloseDbOnDrop,
    /// The directory itself, deleted with the app.
    folder: TempDir,
}

impl TestApp {
    /// A new app that enforces sign-in, whose clock starts now and moves only when the test
    /// moves it.
    pub(crate) async fn new() -> Self {
        Self::with_mode(AuthMode::Enforce).await
    }

    /// A new app in `dir` (reusing an existing database file inside it, if present).
    pub(crate) async fn in_dir(dir: TempDir) -> Self {
        Self::build_in(dir, AuthMode::Enforce, PushSenders::default(), None, None).await
    }

    /// A new app in `dir` whose dependencies `change` customizes (reusing an existing database).
    pub(crate) async fn in_dir_with_dependencies(
        dir: TempDir,
        change: impl FnOnce(Dependencies, &std::path::Path) -> Dependencies,
    ) -> Self {
        Self::build_in(
            dir,
            AuthMode::Enforce,
            PushSenders::default(),
            None,
            Some(Box::new(change)),
        )
        .await
    }

    /// A new app in `mode`.
    pub(crate) async fn with_mode(mode: AuthMode) -> Self {
        Self::with_push(mode, PushSenders::default()).await
    }

    /// A new app in `mode` that pushes through `push`. Its secrets directory is in the app's
    /// own directory.
    pub(crate) async fn with_push(mode: AuthMode, push: PushSenders) -> Self {
        Self::build(mode, push, None, None).await
    }

    /// A new app whose assistant `agent` makes, over the app's database and clock (the
    /// scripted assistant is there too, unused).
    pub(crate) async fn with_agent(
        agent: impl FnOnce(&Database, Arc<ManualClock>) -> Arc<dyn Assistant>,
    ) -> Self {
        Self::build(
            AuthMode::Enforce,
            PushSenders::default(),
            Some(Box::new(move |db, clock, _| agent(db, clock))),
            None,
        )
        .await
    }

    /// A new app whose assistant `agent` makes, over the app's database and clock and given
    /// the app's own directory (its secrets folder is `secrets` there), and whose dependencies
    /// `change` sets.
    pub(crate) async fn with_agent_and(
        agent: impl FnOnce(&Database, Arc<ManualClock>, &std::path::Path) -> Arc<dyn Assistant>,
        change: impl FnOnce(Dependencies, &std::path::Path) -> Dependencies,
    ) -> Self {
        Self::build(
            AuthMode::Enforce,
            PushSenders::default(),
            Some(Box::new(agent)),
            Some(Box::new(change)),
        )
        .await
    }

    /// This app's database and directory, served by a new app as after a restart: its
    /// services start afresh, with a scripted assistant of their own. What this app still runs
    /// goes on, unseen, until the test ends.
    pub(crate) async fn restart(self) -> Self {
        Self::build_in(
            self.folder,
            AuthMode::Enforce,
            PushSenders::default(),
            None,
            None,
        )
        .await
    }

    /// [`Self::restart`], answering with the assistant `agent` makes.
    pub(crate) async fn restart_with_agent(
        self,
        agent: impl FnOnce(&Database, Arc<ManualClock>) -> Arc<dyn Assistant>,
    ) -> Self {
        Self::build_in(
            self.folder,
            AuthMode::Enforce,
            PushSenders::default(),
            Some(Box::new(move |db, clock, _| agent(db, clock))),
            None,
        )
        .await
    }

    async fn build(
        mode: AuthMode,
        push: PushSenders,
        agent: Option<AgentMaker<'_>>,
        change: Option<Change<'_>>,
    ) -> Self {
        Self::build_in(tempfile::tempdir().unwrap(), mode, push, agent, change).await
    }

    async fn build_in(
        dir: TempDir,
        mode: AuthMode,
        push: PushSenders,
        agent: Option<AgentMaker<'_>>,
        change: Option<Change<'_>>,
    ) -> Self {
        let url: DatabaseUrl = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let clock = Arc::new(ManualClock::new(Timestamp::now()));
        let assistant = Arc::new(Scripted::default());
        let mac = Arc::new(FakeMac::default());
        let coding_app = Arc::new(FakeCodingApp::default());
        let task_workers = Arc::new(FakeTaskWorkers::default());
        let answering: Arc<dyn Assistant> = match agent {
            Some(agent) => agent(&db, Arc::clone(&clock), dir.path()),
            None => Arc::clone(&assistant) as _,
        };
        let runners = Arc::new(FakeRunner::default());
        let workers = Arc::new(FakeWorkers::default());
        let browser = Arc::new(FakeBrowser::default());
        let desk = Arc::new(FakeDesk::default());
        let dark_cloud = Arc::new(FakeModel::default());
        let dark_local = Arc::new(FakeModel::default());
        let dependencies = Dependencies {
            ember_models: None,
            clock: Arc::clone(&clock) as _,
            random: Arc::new(OsRandom),
            assistant: answering,
            push,
            secrets_dir: dir.path().join("secrets"),
            mac: Arc::clone(&mac) as _,
            coding_app: Arc::clone(&coding_app) as _,
            workers: Some(Arc::clone(&task_workers) as _),
            thumbnailer: Arc::new(FakeThumbs),
            runners: Arc::clone(&runners) as _,
            home: Some(dir.path().join("home")),
            runner_mcp: Some(dir.path().join("runner-mcp.json")),
            worker_sessions: Arc::clone(&workers) as _,
            assistant_tasks: Arc::clone(&workers) as _,
            private_files: PRIVATE_FILES
                .iter()
                .map(|name| dir.path().join(name))
                .collect(),
            browser: Arc::clone(&browser) as _,
            desk: Some(Arc::clone(&desk) as _),
            chrome_extension_zip: Some(dir.path().join("extension.zip")),
            browser_view: Some("https://view.example.test/".to_owned()),
            dark: DarkModels {
                cloud: Arc::clone(&dark_cloud) as _,
                cloud_label: "Cloud".to_owned(),
                local: Some((Arc::clone(&dark_local) as _, "Local".to_owned())),
            },
            family_directory: Arc::new(FakeFamily::default()),
            plugins: opensecond_server::plugins::builtin_plugins(),
            ..Dependencies::default()
        };
        let dependencies = match change {
            Some(change) => change(dependencies, dir.path()),
            None => dependencies,
        };
        let state = AppState::new(&db, dependencies, mode);
        state.seed_pools().await.unwrap();
        state.plugins().boot().await.unwrap();
        Self {
            clock,
            state,
            url,
            assistant,
            mac,
            coding_app,
            task_workers,
            runners,
            workers,
            root: dir.path().to_path_buf(),
            browser,
            desk,
            dark_cloud,
            dark_local,
            _close_db: CloseDbOnDrop(Some(db)),
            folder: dir,
        }
    }

    /// A new app in `mode` whose dependencies `change` sets (given the default ones and the
    /// app's own directory).
    pub(crate) async fn with_dependencies(
        mode: AuthMode,
        change: impl FnOnce(Dependencies, &std::path::Path) -> Dependencies,
    ) -> Self {
        Self::build(mode, PushSenders::default(), None, Some(Box::new(change))).await
    }

    /// A new app that enforces sign-in, whose Mac (its recorder and calendars) and calls,
    /// voice and health providers are `fakes`.
    pub(crate) async fn with_fakes(fakes: &Fakes) -> Self {
        let mac = Arc::clone(&fakes.mac);
        let personal = fakes.dependencies();
        Self::with_dependencies(AuthMode::Enforce, move |dependencies, _| Dependencies {
            mac: mac as _,
            personal,
            ..dependencies
        })
        .await
    }

    /// A new app that enforces sign-in, with an identity of its own: the key [`MACHINE_SEED`]
    /// makes, called "Test machine", whose pairing links name [`PAIRING_ROUTE`].
    pub(crate) async fn with_machine() -> Self {
        Self::with_dependencies(AuthMode::Enforce, |dependencies, _| Dependencies {
            machine: Some(Arc::new(test_machine())),
            pairing_routes: vec![PAIRING_ROUTE.to_owned()],
            ..dependencies
        })
        .await
    }

    /// Stands for the server's first start with this app's database: it makes the machine's
    /// key beside the database, and the database remembers it.
    pub(crate) async fn serve_once(&self) -> opensecond_identity::SecretKey {
        let db = Database::connect(&self.url).await.unwrap();
        let path = self.dir().join("machine.key");
        let key = opensecond_server::identity::serving_key(&path, &db.settings(), false)
            .await
            .unwrap();
        db.close().await.unwrap();
        key
    }

    /// The app's own directory (its database, uploads and secrets are in it).
    pub(crate) fn dir(&self) -> &std::path::Path {
        &self.root
    }

    /// What the app's clock reads.
    pub(crate) fn clock_now(&self) -> Timestamp {
        opensecond_core::Clock::now(self.clock.as_ref())
    }

    /// Moves the app's clock on by `minutes`.
    pub(crate) fn advance_minutes(&self, minutes: i64) {
        self.clock.advance(SignedDuration::from_mins(minutes));
    }

    /// The whole app, middleware included.
    pub(crate) fn router(&self) -> Router {
        opensecond_server::app::router(self.state.clone(), REQUEST_TIMEOUT)
    }

    /// Sends `request` through the app, without a socket.
    pub(crate) async fn send(&self, request: Request<Body>) -> Response<Body> {
        let method = request.method().to_string();
        let path = documented_path(request.uri().path());
        let response = self.router().oneshot(request).await.unwrap();
        STATUSES_GOT
            .lock()
            .unwrap()
            .insert((method, path, response.status().as_u16()));
        response
    }

    /// Waits until no turn runs or waits, in any room (the talk service's own count of them),
    /// and every reply's push has gone out.
    pub(crate) async fn settle(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            self.state.talk().idle().await;
            self.state.talk().pushed().await;
        })
        .await
        .expect("the turns and their pushes end within 10 s");
    }

    /// A signed-in device's session.
    pub(crate) async fn sign_in(&self) -> Session {
        self.state
            .auth()
            .open_session(&device("laptop-1"))
            .await
            .unwrap()
    }

    /// Sends a request and reads its answer, which must be one the document lists for that
    /// route, with a body that matches the document's schema.
    pub(crate) async fn call(&self, call: Call) -> Answer {
        let method = call.method.clone();
        let path = documented_path(&call.path);
        let response = self.send(call.request()).await;
        let answer = Answer::read(response).await;
        check_against_document(&method, &path, &answer);
        answer
    }
}

/// A request to send.
#[derive(Clone, Debug)]
pub(crate) struct Call {
    method: Method,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    peer: Option<std::net::SocketAddr>,
    direct: bool,
    local: Option<std::net::SocketAddr>,
}

impl Call {
    /// A `GET` of `path`.
    pub(crate) fn get(path: &str) -> Self {
        Self::new(Method::GET, path)
    }

    /// A `DELETE` of `path`.
    pub(crate) fn delete(path: &str) -> Self {
        Self::new(Method::DELETE, path)
    }

    /// A `POST` of `path`, with no body.
    pub(crate) fn post(path: &str) -> Self {
        Self::new(Method::POST, path)
    }

    /// A `PUT` of `path`, with no body.
    pub(crate) fn put(path: &str) -> Self {
        Self::new(Method::PUT, path)
    }

    /// A `PATCH` of `path`, with no body.
    pub(crate) fn patch(path: &str) -> Self {
        Self::new(Method::PATCH, path)
    }

    fn new(method: Method, path: &str) -> Self {
        Self {
            method,
            path: path.to_owned(),
            query: String::new(),
            headers: Vec::new(),
            body: None,
            peer: None,
            direct: false,
            local: None,
        }
    }

    /// From this TCP peer, over a connection the server's own TCP listener accepted (its
    /// connection info and the direct-TCP mark). Without it: a transport that names no peer.
    pub(crate) fn peer(mut self, peer: &str) -> Self {
        self.peer = Some(peer.parse().unwrap());
        self.direct = true;
        self
    }

    /// Over a connection the server's own TCP listener accepted on this local address (the
    /// direct-TCP mark's), from [`Self::peer`]'s peer, or `192.0.2.20:50000` when none is set.
    pub(crate) fn local(mut self, local: &str) -> Self {
        self.local = Some(local.parse().unwrap());
        self.peer = self
            .peer
            .or_else(|| Some("192.0.2.20:50000".parse().unwrap()));
        self.direct = true;
        self
    }

    /// With connection info naming this peer, from a listener other than the server's own TCP
    /// one (a relayed or sealed listener), which doesn't mark its requests as direct.
    pub(crate) fn peer_not_direct(mut self, peer: &str) -> Self {
        self.peer = Some(peer.parse().unwrap());
        self.direct = false;
        self
    }

    /// With this query string (without the `?`).
    pub(crate) fn query(mut self, query: &str) -> Self {
        query.clone_into(&mut self.query);
        self
    }

    /// With this header.
    pub(crate) fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// With the session's access token.
    pub(crate) fn token(self, session: &Session) -> Self {
        let bearer = format!("Bearer {}", session.tokens.access.as_str());
        self.header("authorization", &bearer)
    }

    /// With this JSON body.
    pub(crate) fn json(mut self, body: &Value) -> Self {
        self.body = Some(body.to_string());
        self
    }

    /// With this raw body.
    pub(crate) fn raw(mut self, body: &str) -> Self {
        self.body = Some(body.to_owned());
        self
    }

    /// The request, to send by hand (for a streamed answer).
    pub(crate) fn request(self) -> Request<Body> {
        let uri = if self.query.is_empty() {
            self.path
        } else {
            format!("{}?{}", self.path, self.query)
        };
        let mut request = Request::builder().method(self.method).uri(uri);
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        if self.body.is_some() {
            request = request.header("content-type", "application/json");
        }
        if let Some(peer) = self.peer {
            request = request.extension(axum::extract::ConnectInfo(peer));
        }
        if self.direct {
            request = request.extension(opensecond_server::peer::DirectTcp { local: self.local });
        }
        request
            .body(self.body.map_or_else(Body::empty, Body::from))
            .unwrap()
    }
}

/// An answer, read whole.
#[derive(Debug)]
pub(crate) struct Answer {
    /// Its status.
    pub(crate) status: StatusCode,
    /// Its headers.
    pub(crate) headers: axum::http::HeaderMap,
    /// Its body, as text (lossy for a body that isn't).
    pub(crate) text: String,
    /// Its body, as bytes.
    pub(crate) bytes: Vec<u8>,
}

impl Answer {
    /// Reads `response` whole.
    pub(crate) async fn read(response: Response<Body>) -> Self {
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Self {
            status,
            headers,
            text: String::from_utf8_lossy(&bytes).into_owned(),
            bytes: bytes.to_vec(),
        }
    }

    /// The body as JSON.
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|error| panic!("not JSON ({error}): {}", self.text))
    }

    /// The body read as `T`: the contract type the route answers with.
    pub(crate) fn read_as<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|error| panic!("not the contract's type ({error}): {}", self.text))
    }

    /// A header's value.
    pub(crate) fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("no {name} header"))
            .to_str()
            .unwrap()
    }
}

/// The document's path for a request's `path`: a stored file's is `/uploads/{path}`; any
/// other is the path itself, or the template with parameters (`/s/{token}`) it matches,
/// segment by segment.
pub(crate) fn documented_path(path: &str) -> String {
    if path.starts_with(opensecond_api::paths::FILES) {
        return "/uploads/{path}".to_owned();
    }
    let document = document();
    let paths = document["paths"].as_object().unwrap();
    if paths.contains_key(path) {
        return path.to_owned();
    }
    let segments: Vec<&str> = path.split('/').collect();
    paths
        .keys()
        .find(|template| {
            let parts: Vec<&str> = template.split('/').collect();
            parts.len() == segments.len()
                && parts.iter().zip(&segments).all(|(part, segment)| {
                    part == segment
                        || (part.starts_with('{') && part.ends_with('}'))
                        || part.split_once('{').is_some_and(|(prefix, rest)| {
                            rest.ends_with('}') && segment.starts_with(prefix)
                        })
                })
        })
        .cloned()
        .unwrap_or_else(|| path.to_owned())
}

/// The document, as JSON.
pub(crate) fn document() -> Value {
    serde_json::from_str(opensecond_server::openapi_json().unwrap()).unwrap()
}

/// Fails unless the document lists `answer`'s status for `method` `path` and, for a JSON
/// answer, the body matches that response's schema.
pub(crate) fn check_against_document(method: &Method, path: &str, answer: &Answer) {
    let document = document();
    let operation = &document["paths"][path][method.as_str().to_lowercase()];
    assert!(
        operation.is_object(),
        "{method} {path} is not in the document"
    );
    let status = answer.status.as_u16().to_string();
    let response = &operation["responses"][&status];
    assert!(
        response.is_object(),
        "{method} {path} answered {status}, which the document doesn't list: {}",
        answer.text
    );
    let Some(schema) = response["content"]["application/json"]["schema"].as_object() else {
        return;
    };
    let mut root = document.clone();
    for (key, value) in schema {
        root[key] = value.clone();
    }
    let validator = jsonschema::validator_for(&root)
        .unwrap_or_else(|error| panic!("{method} {path} {status}: not a schema: {error}"));
    let body = answer.json();
    let errors: Vec<String> = validator
        .iter_errors(&body)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect();
    assert!(
        errors.is_empty(),
        "{method} {path} {status}: the body doesn't match the document: {errors:#?}\n{}",
        answer.text
    );
}

/// A fixture of the contract (`crates/opensecond-api/tests/fixtures`), as JSON.
pub(crate) fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../opensecond-api/tests/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// Fails unless every key `ours` writes is one the fixture has, at every depth (arrays by
/// their first element): the server writes the contract's shape, never a field of its own.
pub(crate) fn assert_keys_within(ours: &Value, fixture: &Value, at: &str) {
    match (ours, fixture) {
        (Value::Object(ours), Value::Object(theirs)) => {
            for (key, value) in ours {
                let theirs = theirs
                    .get(key)
                    .unwrap_or_else(|| panic!("{at}.{key} is not in the fixture"));
                assert_keys_within(value, theirs, &format!("{at}.{key}"));
            }
        }
        (Value::Array(ours), Value::Array(theirs)) => {
            if let (Some(ours), Some(theirs)) = (ours.first(), theirs.first()) {
                assert_keys_within(ours, theirs, &format!("{at}[0]"));
            }
        }
        _ => {}
    }
}

/// The seed of the key [`TestApp::with_machine`]'s machine has.
pub(crate) const MACHINE_SEED: [u8; 32] = [7; 32];

/// The route [`TestApp::with_machine`]'s pairing links name.
pub(crate) const PAIRING_ROUTE: &str = "http://192.0.2.10:18990";

/// The machine [`TestApp::with_machine`] has.
pub(crate) fn test_machine() -> opensecond_server::identity::Machine {
    opensecond_server::identity::Machine::new(
        opensecond_identity::SecretKey::from_bytes(&MACHINE_SEED),
        "Test machine".parse().unwrap(),
    )
}

/// A device as an app would describe itself.
pub(crate) fn device(install: &str) -> DeviceDetails {
    DeviceDetails::new(Some("Room 2 laptop"), Some("Example 1"), Some(install))
}

/// A `GET` of `path` with no body, as a raw request.
pub(crate) fn get(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

/// A response's body, as JSON.
pub(crate) async fn json(response: Response<Body>) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

/// The refusal in `result`; fails the test on anything else.
pub(crate) fn refusal<T: std::fmt::Debug>(result: Result<T, PairingError>) -> PairingRefusal {
    match result {
        Err(PairingError::Refused(refusal)) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The assistant of the tests: it says its steps, then gives its reply. A turn can be held at
/// its first step until the test lets it go, to watch it while it runs.
#[derive(Debug)]
pub(crate) struct Scripted {
    script: Mutex<Script>,
    gate: watch::Sender<(bool, u64)>,
}

impl Default for Scripted {
    fn default() -> Self {
        Self {
            script: Mutex::default(),
            gate: watch::channel((false, 0)).0,
        }
    }
}

#[derive(Debug, Default)]
struct Script {
    steps: Vec<String>,
    reply: Option<String>,
    reply_queue: VecDeque<Option<String>>,
    fail: bool,
    panic: bool,
    turns: Vec<Turn>,
}

impl Scripted {
    /// Its next turns say `steps`, then answer `reply`.
    pub(crate) fn answers(&self, steps: &[&str], reply: Option<&str>) {
        let mut script = self.script.lock().unwrap();
        script.steps = steps.iter().map(|step| (*step).to_owned()).collect();
        script.reply = reply.map(str::to_owned);
        script.reply_queue.clear();
        script.fail = false;
        script.panic = false;
    }

    /// Scripts a sequence of distinct replies consumed one per turn (falling back to the last
    /// configured `reply` once empty).
    pub(crate) fn answers_sequence(&self, replies: &[Option<&str>]) {
        let mut script = self.script.lock().unwrap();
        script.reply_queue = replies
            .iter()
            .map(|reply| reply.map(str::to_owned))
            .collect();
        script.fail = false;
        script.panic = false;
    }

    /// Its next turns fail.
    pub(crate) fn fails(&self) {
        self.script.lock().unwrap().fail = true;
    }

    /// Its next turns panic, after their steps.
    pub(crate) fn panics(&self) {
        self.script.lock().unwrap().panic = true;
    }

    /// Its next turns wait after their first step until [`Self::release`].
    pub(crate) fn hold(&self) {
        self.gate.send_modify(|(held, _)| *held = true);
    }

    /// Lets a held turn go on.
    pub(crate) fn release(&self) {
        self.gate.send_modify(|(held, generation)| {
            *held = false;
            *generation = generation.wrapping_add(1);
        });
    }

    /// The turns it was given.
    pub(crate) fn turns(&self) -> Vec<Turn> {
        self.script.lock().unwrap().turns.clone()
    }
}

/// A failing assistant's error.
#[derive(Debug, thiserror::Error)]
#[error("the scripted assistant was told to fail")]
struct ScriptedFailure;

impl Assistant for Scripted {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            let mut gate = self.gate.subscribe();
            let (held, generation) = *gate.borrow_and_update();
            let (steps, reply, fail, panic) = {
                let mut script = self.script.lock().unwrap();
                script.turns.push(turn);
                (
                    script.steps.clone(),
                    script
                        .reply_queue
                        .pop_front()
                        .unwrap_or_else(|| script.reply.clone()),
                    script.fail,
                    script.panic,
                )
            };
            for (n, step) in steps.iter().enumerate() {
                live.doing(step.clone());
                if n == 0 && held {
                    drop(
                        gate.wait_for(|(is_held, current)| !*is_held || *current != generation)
                            .await,
                    );
                }
            }
            assert!(!panic, "the scripted assistant was told to panic");
            if fail {
                return Err(AssistantError::new(ScriptedFailure));
            }
            Ok(reply)
        })
    }
}

/// The MCP endpoint's path.
const MCP: &str = opensecond_api::paths::MCP_ROOM;

impl TestApp {
    /// Issues a scoped chat-turn bearer token bound to `room`'s actual agent, space, and fence.
    pub(crate) async fn issue_room_token(&self, room: RoomId) -> opensecond_core::Token {
        use opensecond_core::agents::AgentId;
        use opensecond_core::execution::{
            EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
        };
        use opensecond_core::task::ThreadAssignee;
        let db = Database::connect(&self.url).await.unwrap();
        let space_id = db
            .tasks()
            .space_of_room(room)
            .await
            .unwrap()
            .unwrap_or(opensecond_core::SpaceId::PERSONAL);
        let dm_agent = db.agents().by_dm_room(room).await.unwrap();
        let task_id = db.rooms().get(room).await.unwrap().and_then(|r| r.task);
        let assignee = match task_id {
            Some(tid) => db
                .tasks()
                .assignee_of_task(tid)
                .await
                .unwrap()
                .map(|(_, a)| a),
            None => None,
        };
        let fence_opt = db.tasks().fence_token_of(room).await.unwrap();
        let thread_id = fence_opt.map(|_| room);
        let fence_token = fence_opt.unwrap_or(1);
        let (actor_agent_id, lane) = if room == RoomId::MAIN {
            (
                AgentId::MAIN,
                opensecond_server::services::agent_turns::direct_dm_lane(
                    RoomId::MAIN,
                    AgentId::MAIN,
                ),
            )
        } else if let Some(agent) = dm_agent {
            let id = agent.id;
            (
                id.clone(),
                opensecond_server::services::agent_turns::direct_dm_lane(room, id),
            )
        } else if task_id.is_some() {
            let id = match assignee {
                Some(ThreadAssignee::Agent(id)) => id,
                Some(ThreadAssignee::Human) | None => AgentId::MAIN,
            };
            (
                id.clone(),
                ExecutionLaneKey::ThreadWork {
                    thread_id: room,
                    agent_id: id,
                },
            )
        } else {
            (
                AgentId::MAIN,
                ExecutionLaneKey::Channel {
                    scope_id: room,
                    agent_id: AgentId::MAIN,
                },
            )
        };
        self.state
            .execution_tokens()
            .issue_or_reuse_chat(
                ExecutionIdentity {
                    actor_agent_id,
                    space_id,
                    scope_id: room,
                    thread_id,
                    run_id: None,
                    session_id: None,
                    runtime_kind: RuntimeKind::ChatTurn,
                    policy: ExecutionPolicy::Interactive,
                    lane,
                    fence_token,
                    delegation: None,
                    is_guest: false,
                },
                EndpointKind::Room,
                task_id,
                None,
            )
            .unwrap()
    }

    /// Issues a scoped `/mcp/hut` bearer token bound to `room` and `machine`.
    pub(crate) async fn issue_hut_token(
        &self,
        room: RoomId,
        machine: &str,
    ) -> opensecond_core::Token {
        use opensecond_core::agents::AgentId;
        use opensecond_core::execution::{
            EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
        };
        use opensecond_core::task::ThreadAssignee;
        let db = Database::connect(&self.url).await.unwrap();
        let space_id = db
            .tasks()
            .space_of_room(room)
            .await
            .unwrap()
            .unwrap_or(opensecond_core::SpaceId::PERSONAL);
        let dm_agent = db.agents().by_dm_room(room).await.unwrap();
        let task_id = db.rooms().get(room).await.unwrap().and_then(|r| r.task);
        let actor_agent_id = if let Some(agent) = dm_agent {
            agent.id
        } else if let Some(tid) = task_id {
            match db
                .tasks()
                .assignee_of_task(tid)
                .await
                .unwrap()
                .map(|(_, a)| a)
            {
                Some(ThreadAssignee::Agent(id)) => id,
                Some(ThreadAssignee::Human) | None => AgentId::MAIN,
            }
        } else {
            AgentId::MAIN
        };
        let fence_token = db.tasks().fence_token_of(room).await.unwrap().unwrap_or(1);
        let lane = if task_id.is_some() {
            ExecutionLaneKey::ThreadWork {
                thread_id: room,
                agent_id: actor_agent_id.clone(),
            }
        } else {
            opensecond_server::services::agent_turns::direct_dm_lane(room, actor_agent_id.clone())
        };
        self.state
            .execution_tokens()
            .issue_or_reuse_chat(
                ExecutionIdentity {
                    actor_agent_id,
                    space_id,
                    scope_id: room,
                    thread_id: Some(room),
                    run_id: None,
                    session_id: None,
                    runtime_kind: RuntimeKind::ChatTurn,
                    policy: ExecutionPolicy::Interactive,
                    lane,
                    fence_token,
                    delegation: None,
                    is_guest: false,
                },
                EndpointKind::Hut,
                task_id,
                Some(machine.to_owned()),
            )
            .unwrap()
    }

    /// Issues a persisted `/mcp/runner` bearer token bound to `task`'s thread room, agent,
    /// Space, session id, machine, and fence.
    pub(crate) async fn issue_runner_token(
        &self,
        task: opensecond_core::task::TaskId,
        session_id: &str,
        machine: &str,
    ) -> opensecond_core::Token {
        use opensecond_core::agents::AgentId;
        use opensecond_core::execution::{
            EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
        };
        use opensecond_core::task::ThreadAssignee;
        let db = Database::connect(&self.url).await.unwrap();
        let (room, assignee) = db
            .tasks()
            .assignee_of_task(task)
            .await
            .unwrap()
            .expect("task must exist");
        let space_id = db
            .tasks()
            .space_of_room(room)
            .await
            .unwrap()
            .unwrap_or(opensecond_core::SpaceId::PERSONAL);
        let fence_token = db
            .tasks()
            .fence_token_of_task(task)
            .await
            .unwrap()
            .unwrap_or(1);
        let actor_agent_id = match assignee {
            ThreadAssignee::Agent(id) => id,
            ThreadAssignee::Human => AgentId::MAIN,
        };
        self.state
            .execution_tokens()
            .issue(
                ExecutionIdentity {
                    actor_agent_id: actor_agent_id.clone(),
                    space_id,
                    scope_id: room,
                    thread_id: Some(room),
                    run_id: None,
                    session_id: Some(session_id.to_owned()),
                    runtime_kind: RuntimeKind::CodingRunner,
                    policy: ExecutionPolicy::Coding,
                    lane: ExecutionLaneKey::ThreadWork {
                        thread_id: room,
                        agent_id: actor_agent_id,
                    },
                    fence_token,
                    delegation: None,
                    is_guest: false,
                },
                EndpointKind::Runner,
                Some(task),
                Some(machine.to_owned()),
                None,
            )
            .await
            .unwrap()
    }

    /// A JSON-RPC request to the endpoint as `room`'s agent session.
    pub(crate) async fn rpc_in(&self, room: RoomId, method: &str, params: Value) -> Answer {
        let token = self.issue_room_token(room).await;
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        self.call(
            Call::post(MCP)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header("accept", "application/json, text/event-stream")
                .json(&body),
        )
        .await
    }

    /// A JSON-RPC request to the endpoint as Main's agent session.
    pub(crate) async fn rpc(&self, method: &str, params: Value) -> Answer {
        self.rpc_in(RoomId::MAIN, method, params).await
    }

    /// `tools/call` of `name` with `arguments` as `room`'s agent session.
    pub(crate) async fn call_tool_in(
        &self,
        room: RoomId,
        name: &str,
        arguments: Value,
    ) -> CallToolResult {
        let answer = self
            .rpc_in(
                room,
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await;
        assert_eq!(answer.status, 200, "{}", answer.text);
        let reply: RpcResponse = answer.read_as();
        assert_eq!(reply.id, json!(7));
        serde_json::from_value(reply.result.unwrap()).unwrap()
    }

    /// `tools/call` of `name` with `arguments`: its result.
    pub(crate) async fn call_tool(&self, name: &str, arguments: Value) -> CallToolResult {
        self.call_tool_in(RoomId::MAIN, name, arguments).await
    }
}

/// The one text of a tool's result.
pub(crate) fn text(result: &CallToolResult) -> &str {
    assert_eq!(result.content.len(), 1, "{result:?}");
    result.content[0].as_text().unwrap()
}
