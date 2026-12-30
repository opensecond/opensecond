//! The runners' own connections to the server (`GET /api/runner/connect`), for runners the
//! server can't call: one behind NAT, or one with no address of its own.
//!
//! A runner dials out with its token and keeps one WebSocket open; [`RunnerLinks`] keeps the
//! live one of each runner, by name, and [`RunnerLink`] sends the server's requests over it in
//! [`opensecond_api::runner::link`]'s frames: the very requests the server makes of a runner's
//! HTTP API, answered as that API answers them. Many run at once on one connection, each
//! under its own id. Which way a call goes, over the connection or to the runner's address, is
//! [`crate::runner_api::LinkedRunners`]' choice.
//!
//! A new connection from a runner replaces its old one. When a connection is replaced, drops
//! or is silent for [`SILENT_SECS`] seconds, every request still on it fails at once with
//! "didn't answer (the connection dropped)", and the runner's next calls go to its address, if
//! it has one, until it connects again.
//!
//! Flow: a request's answer waits in a small queue of its own until its caller reads it; a
//! caller that falls [`STALL`] behind loses its request (it is cancelled on the runner), so one
//! slow reader holds up the others for that long at most. An upload's parts are sent only as fast as the
//! socket takes them.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt as _, StreamExt as _};
use opensecond_api::runner::link::{
    CHUNK_BODY, CHUNK_HEADER, CHUNK_MAX, Chunk, FromRunner, LinkRequest, SILENT_SECS, ToRunner,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::runner_api::{
    ANSWER_LIMIT, ByteStream, CALL_WAIT, FILE_WAIT, HEALTH_WAIT, REFUSAL_LIMIT, RunnerError, Verb,
    answer_of, refusal,
};

/// How long an answer's part may wait for its caller to read the one before.
pub const STALL: Duration = Duration::from_secs(5);

/// How many parts of one answer wait for their caller at most.
const WAITING_PARTS: usize = 64;

/// How many upload parts wait for the socket at most.
const WAITING_UPLOAD: usize = 16;

/// The most a runner's message may be: a body part and its header, or an answer's head.
pub const MESSAGE_MAX: usize = 1 << 20;

// A runner's largest body part fits.
const _: () = assert!(CHUNK_HEADER + CHUNK_MAX <= MESSAGE_MAX);

/// What a dropped connection's requests fail with.
const DROPPED: &str = "the connection dropped";

/// The live connection of each runner that has one, by its name. Cheap to clone: clones share
/// the connections.
#[derive(Clone, Debug)]
pub struct RunnerLinks {
    links: Arc<Mutex<HashMap<String, Arc<Link>>>>,
    generation: Arc<AtomicU64>,
    connected_tx: broadcast::Sender<String>,
    versioner:
        Arc<std::sync::OnceLock<opensecond_server_foundation::state_version::StateVersioner>>,
}

impl Default for RunnerLinks {
    fn default() -> Self {
        let (connected_tx, _) = broadcast::channel(64);
        Self {
            links: Arc::default(),
            generation: Arc::default(),
            connected_tx,
            versioner: Arc::default(),
        }
    }
}

impl RunnerLinks {
    /// No connection yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches the [`StateVersioner`](opensecond_server_foundation::state_version::StateVersioner) bumped on
    /// runner link connect/disconnect changes.
    pub fn use_versioner(
        &self,
        versioner: opensecond_server_foundation::state_version::StateVersioner,
    ) {
        drop(self.versioner.set(versioner));
    }

    /// Subscribes to runner machine names as live WebSocket links connect.
    #[must_use]
    pub fn on_connect(&self) -> broadcast::Receiver<String> {
        self.connected_tx.subscribe()
    }

    /// `machine`'s live connection, if it has one.
    #[must_use]
    pub fn get(&self, machine: &str) -> Option<RunnerLink> {
        self.lock()
            .get(machine)
            .filter(|link| !link.gone.is_cancelled())
            .map(|link| RunnerLink(Arc::clone(link)))
    }

    /// Whether `machine` has a live connection.
    #[must_use]
    pub fn is_connected(&self, machine: &str) -> bool {
        self.get(machine).is_some()
    }

    /// Closes `machine`'s connection, if it has one (a forgotten runner): its requests fail as
    /// unanswered.
    pub fn close(&self, machine: &str) {
        if let Some(link) = self.lock().remove(machine) {
            link.gone.cancel();
            if let Some(versioner) = self.versioner.get() {
                versioner.bump_global();
            }
        }
    }

    /// Serves `machine`'s new connection until it drops, is replaced or is closed.
    pub async fn serve(&self, machine: String, socket: WebSocket) {
        let (control, mut control_out) = mpsc::unbounded_channel::<Message>();
        let (data, mut data_out) = mpsc::channel::<Message>(WAITING_UPLOAD);
        let link = Arc::new(Link {
            machine: machine.clone(),
            generation: self.generation.fetch_add(1, Ordering::Relaxed),
            control,
            data,
            pending: Mutex::default(),
            next: AtomicU64::new(1),
            gone: CancellationToken::new(),
        });
        if let Some(old) = self.lock().insert(machine.clone(), Arc::clone(&link)) {
            old.gone.cancel();
            tracing::info!(runner = %machine, "a runner connected again; its older connection is closed");
        } else {
            tracing::info!(runner = %machine, "a runner connected");
        }
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        drop(self.connected_tx.send(machine.clone()));
        let (mut sink, mut stream) = socket.split();
        let writer = async {
            loop {
                let message = tokio::select! {
                    biased;
                    () = link.gone.cancelled() => break,
                    Some(message) = control_out.recv() => message,
                    Some(message) = data_out.recv() => message,
                };
                if sink.send(message).await.is_err() {
                    break;
                }
            }
            drop(sink.send(Message::Close(None)).await);
        };
        let reader = async {
            let silent = Duration::from_secs(SILENT_SECS);
            loop {
                let next = tokio::select! {
                    () = link.gone.cancelled() => break,
                    next = tokio::time::timeout(silent, stream.next()) => next,
                };
                match next {
                    Ok(Some(Ok(Message::Text(text)))) => link.take_text(text.as_str()).await,
                    Ok(Some(Ok(Message::Binary(bytes)))) => link.take_chunk(&bytes).await,
                    Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                    Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) | Err(_) => break,
                }
            }
        };
        tokio::select! {
            () = writer => {}
            () = reader => {}
        }
        link.gone.cancel();
        link.pending().clear();
        let removed = {
            let mut links = self.lock();
            if links
                .get(&machine)
                .is_some_and(|live| live.generation == link.generation)
            {
                links.remove(&machine);
                tracing::info!(runner = %machine, "a runner's connection closed");
                true
            } else {
                false
            }
        };
        if removed && let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Link>>> {
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One runner's connection.
#[derive(Debug)]
struct Link {
    machine: String,
    generation: u64,
    /// Requests, cancels and the ends of uploads, sent before any upload's parts.
    control: mpsc::UnboundedSender<Message>,
    /// Uploads: their requests, parts and ends, in order, as fast as the socket takes them.
    data: mpsc::Sender<Message>,
    /// The requests waiting for their answer, by id.
    pending: Mutex<HashMap<u64, mpsc::Sender<Part>>>,
    next: AtomicU64,
    gone: CancellationToken,
}

/// A part of a request's answer.
#[derive(Debug)]
enum Part {
    Head { status: u16 },
    Body(Bytes),
    End(Option<String>),
}

impl Link {
    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<u64, mpsc::Sender<Part>>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A text message from the runner: an answer's head or end. Anything else is skipped.
    async fn take_text(&self, text: &str) {
        match serde_json::from_str::<FromRunner>(text) {
            Ok(FromRunner::Head { id, status, .. }) => {
                self.deliver(id, Part::Head { status }).await;
            }
            Ok(FromRunner::End { id, error }) => {
                let waiting = self.pending().remove(&id);
                if let Some(waiting) = waiting {
                    drop(tokio::time::timeout(STALL, waiting.send(Part::End(error))).await);
                }
            }
            Ok(_) | Err(_) => {
                tracing::debug!(runner = %self.machine, "a message from a runner that isn't a frame");
            }
        }
    }

    /// A binary message from the runner: a part of an answer's body.
    async fn take_chunk(&self, message: &[u8]) {
        if let Some(chunk) = Chunk::parse(message).filter(|chunk| chunk.kind == CHUNK_BODY) {
            self.deliver(chunk.id, Part::Body(Bytes::copy_from_slice(chunk.bytes)))
                .await;
        }
    }

    /// Hands `part` to request `id`'s caller; a caller that is gone or [`STALL`] behind loses
    /// the request, which is cancelled on the runner.
    async fn deliver(&self, id: u64, part: Part) {
        let waiting = self.pending().get(&id).cloned();
        let Some(waiting) = waiting else {
            return;
        };
        if !matches!(
            tokio::time::timeout(STALL, waiting.send(part)).await,
            Ok(Ok(()))
        ) {
            self.pending().remove(&id);
            self.cancel(id);
        }
    }

    fn cancel(&self, id: u64) {
        if let Ok(text) = serde_json::to_string(&ToRunner::Cancel { id }) {
            drop(self.control.send(Message::Text(text.into())));
        }
    }

    fn unreachable(&self, cause: &str) -> RunnerError {
        RunnerError::Unreachable {
            machine: self.machine.clone(),
            cause: cause.to_owned(),
        }
    }
}

/// A live connection to one runner, to send it requests.
#[derive(Clone, Debug)]
pub struct RunnerLink(Arc<Link>);

/// One request on a connection, until its answer is read or it is dropped (and so cancelled).
#[derive(Debug)]
struct Exchange {
    link: Arc<Link>,
    id: u64,
    answer: mpsc::Receiver<Part>,
    ended: bool,
}

impl Drop for Exchange {
    fn drop(&mut self) {
        if !self.ended {
            self.link.pending().remove(&self.id);
            self.link.cancel(self.id);
        }
    }
}

impl Exchange {
    /// The answer's status.
    async fn status(&mut self) -> Result<u16, RunnerError> {
        match self.answer.recv().await {
            Some(Part::Head { status }) => Ok(status),
            Some(Part::End(_)) => {
                self.ended = true;
                Err(self.link.unreachable("it answered nothing"))
            }
            Some(Part::Body(_)) | None => Err(self.link.unreachable(DROPPED)),
        }
    }

    /// The body's next part; `None` once it is complete.
    async fn part(&mut self) -> Result<Option<Bytes>, RunnerError> {
        match self.answer.recv().await {
            Some(Part::Body(bytes)) => Ok(Some(bytes)),
            Some(Part::End(None)) => {
                self.ended = true;
                Ok(None)
            }
            Some(Part::End(Some(error))) => {
                self.ended = true;
                Err(self.link.unreachable(&error))
            }
            Some(Part::Head { .. }) | None => Err(self.link.unreachable(DROPPED)),
        }
    }

    /// The body, `limit` bytes of it at most (the rest is not read, and the request is
    /// cancelled).
    async fn read(&mut self, limit: usize) -> Result<Vec<u8>, RunnerError> {
        let mut body = Vec::new();
        while let Some(part) = self.part().await? {
            let room = limit - body.len();
            if part.len() > room {
                body.extend_from_slice(&part[..room]);
                break;
            }
            body.extend_from_slice(&part);
        }
        Ok(body)
    }

    /// The JSON answer of a request answered whole: its body, or its refusal.
    async fn answer(&mut self) -> Result<Value, RunnerError> {
        let status = self.status().await?;
        if (200..300).contains(&status) {
            Ok(answer_of(&self.read(ANSWER_LIMIT).await?))
        } else {
            Err(refusal(&self.read(REFUSAL_LIMIT).await?, status))
        }
    }
}

/// A request's method, path and query, as one call names them.
fn request(method: &str, path: &str, token: Option<&str>) -> LinkRequest {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut headers = BTreeMap::new();
    if let Some(token) = token {
        headers.insert("authorization".to_owned(), format!("Bearer {token}"));
    }
    LinkRequest {
        id: 0,
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        headers,
        body: None,
        streamed: false,
    }
}

impl RunnerLink {
    /// Sends `request` and waits for nothing: its answer comes to the exchange.
    async fn start(&self, mut request: LinkRequest) -> Result<Exchange, RunnerError> {
        let link = &self.0;
        let id = link.next.fetch_add(1, Ordering::Relaxed);
        request.id = id;
        let (waiting, answer) = mpsc::channel(WAITING_PARTS);
        link.pending().insert(id, waiting);
        let exchange = Exchange {
            link: Arc::clone(link),
            id,
            answer,
            ended: false,
        };
        let streamed = request.streamed;
        let text = serde_json::to_string(&ToRunner::Request(request))
            .map_err(|error| RunnerError::Local(error.to_string()))?;
        let message = Message::Text(text.into());
        let sent = if exchange.link.gone.is_cancelled() {
            false
        } else if streamed {
            // An upload's request goes the way its parts go, so it is sent before them.
            link.data.send(message).await.is_ok()
        } else {
            link.control.send(message).is_ok()
        };
        if sent {
            Ok(exchange)
        } else {
            Err(link.unreachable(DROPPED))
        }
    }

    /// One request answered with JSON, within [`CALL_WAIT`].
    pub(crate) async fn call(
        &self,
        verb: Verb,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
    ) -> Result<Value, RunnerError> {
        let method = match verb {
            Verb::Get => "GET",
            Verb::Post => "POST",
            Verb::Put => "PUT",
            Verb::Delete => "DELETE",
        };
        let mut asked = request(method, path, token);
        if let Some(body) = body {
            asked
                .headers
                .insert("content-type".to_owned(), "application/json".to_owned());
            asked.body = Some(body.to_string());
        }
        self.within(CALL_WAIT, async { self.start(asked).await?.answer().await })
            .await
    }

    /// `GET path`, its body as it comes (a live stream); dropping the stream before its end
    /// cancels the request on the runner. Its head is waited for [`CALL_WAIT`] at most.
    pub(crate) async fn stream(
        &self,
        path: &str,
        token: Option<&str>,
    ) -> Result<ByteStream, RunnerError> {
        let exchange = self
            .within(CALL_WAIT, async {
                let mut exchange = self.start(request("GET", path, token)).await?;
                let status = exchange.status().await?;
                if (200..300).contains(&status) {
                    Ok(exchange)
                } else {
                    Err(refusal(&exchange.read(REFUSAL_LIMIT).await?, status))
                }
            })
            .await?;
        Ok(parts(exchange))
    }

    /// `PUT path` with the file at `file` as the body, sent in parts: its JSON answer, within
    /// [`FILE_WAIT`].
    pub(crate) async fn upload(
        &self,
        path: &str,
        file: &Path,
        token: Option<&str>,
    ) -> Result<Value, RunnerError> {
        let mut opened = tokio::fs::File::open(file)
            .await
            .map_err(|error| RunnerError::Local(format!("could not open it: {error}")))?;
        let size = opened
            .metadata()
            .await
            .map_err(|error| RunnerError::Local(format!("could not read it: {error}")))?
            .len();
        let mut asked = request("PUT", path, token);
        asked.headers.insert(
            "content-type".to_owned(),
            "application/octet-stream".to_owned(),
        );
        asked
            .headers
            .insert("content-length".to_owned(), size.to_string());
        asked.streamed = true;
        self.within(FILE_WAIT, async {
            let mut exchange = self.start(asked).await?;
            let id = exchange.id;
            let data = exchange.link.data.clone();
            let parts_sent = async move {
                let mut buffer = vec![0; CHUNK_MAX];
                loop {
                    let read = opened.read(&mut buffer).await.map_err(|error| {
                        RunnerError::Local(format!("could not read it: {error}"))
                    })?;
                    if read == 0 {
                        break;
                    }
                    let message = Message::Binary(Chunk::body(id, &buffer[..read]).into());
                    if data.send(message).await.is_err() {
                        return Ok(());
                    }
                }
                if let Ok(text) = serde_json::to_string(&ToRunner::End { id }) {
                    drop(data.send(Message::Text(text.into())).await);
                }
                Ok::<(), RunnerError>(())
            };
            // The runner may answer before the whole file is sent (a refusal): its answer
            // is the call's, and the rest of the file isn't sent.
            let answer = exchange.answer();
            tokio::pin!(parts_sent, answer);
            tokio::select! {
                answer = &mut answer => answer,
                sent = &mut parts_sent => {
                    sent?;
                    answer.await
                }
            }
        })
        .await
    }

    /// `GET path` into the file `to`, `limit` bytes at most: how many came, within
    /// [`FILE_WAIT`].
    pub(crate) async fn download(
        &self,
        path: &str,
        to: &Path,
        limit: u64,
        token: Option<&str>,
    ) -> Result<u64, RunnerError> {
        self.within(FILE_WAIT, async {
            let mut exchange = self.start(request("GET", path, token)).await?;
            let status = exchange.status().await?;
            if !(200..300).contains(&status) {
                return Err(refusal(&exchange.read(REFUSAL_LIMIT).await?, status));
            }
            let local = |error: std::io::Error| RunnerError::Local(error.to_string());
            let mut file = tokio::fs::File::create(to).await.map_err(local)?;
            let mut got: u64 = 0;
            while let Some(part) = exchange.part().await? {
                got += part.len() as u64;
                if got > limit {
                    return Err(RunnerError::Local("over the limit".to_owned()));
                }
                file.write_all(&part).await.map_err(local)?;
            }
            file.flush().await.map_err(local)?;
            Ok(got)
        })
        .await
    }

    /// Whether the runner answers its health over the connection, within [`HEALTH_WAIT`].
    pub(crate) async fn health(&self, token: Option<&str>) -> Result<(), String> {
        let answered = tokio::time::timeout(HEALTH_WAIT, async {
            let mut exchange = self.start(request("GET", "/health", token)).await?;
            exchange.status().await
        })
        .await;
        match answered {
            Ok(Ok(status)) if (200..300).contains(&status) => Ok(()),
            Ok(Ok(status)) => Err(format!("answered {status}")),
            Ok(Err(error)) => Err(format!("not reachable ({})", cause_of(&error))),
            Err(_) => Err("not reachable (timed out)".to_owned()),
        }
    }

    /// `work`, or "didn't answer (timed out)" after `wait`.
    async fn within<T>(
        &self,
        wait: Duration,
        work: impl Future<Output = Result<T, RunnerError>>,
    ) -> Result<T, RunnerError> {
        tokio::time::timeout(wait, work)
            .await
            .unwrap_or_else(|_| Err(self.0.unreachable("timed out")))
    }
}

/// An unanswered call's cause, in a few words.
fn cause_of(error: &RunnerError) -> String {
    match error {
        RunnerError::Unreachable { cause, .. } => cause.clone(),
        other => other.to_string(),
    }
}

/// An answer's body parts as a stream, until its end; the exchange goes with it, so dropping
/// the stream cancels the request.
fn parts(exchange: Exchange) -> ByteStream {
    futures_util::stream::unfold(Some(exchange), |exchange| async move {
        let mut exchange = exchange?;
        match exchange.part().await {
            Ok(Some(bytes)) => Some((Ok(bytes), Some(exchange))),
            Ok(None) => None,
            Err(error) => Some((Err(error), None)),
        }
    })
    .boxed()
}
