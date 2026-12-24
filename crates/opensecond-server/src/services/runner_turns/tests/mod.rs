//! Shared mock runner and fixture builders for hut turn tests.

mod turns;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use futures_util::future::BoxFuture;
use futures_util::stream;
use jiff::Timestamp;
use opensecond_api::room_target::{PinnedTarget, RoomTarget, RoomTargetChange};
use opensecond_core::{Clock, OsRandom, RandomSource, RoomId};
use opensecond_db::Database;
use serde_json::{Value, json};

use super::{RunnerAssistant, RunnerParts as RunnerTurnParts};
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::activity::ActivityLog;
use crate::services::coding_app::NoCodingApp;
use crate::services::ember_model::{Catalog, CatalogModel, EmberModels, Provider};
use crate::services::live::LiveHub;
use crate::services::machines::MachineService;
use crate::services::private::PrivatePaths;
use crate::services::room_target::{RoomTargetParts, RoomTargetService};
use crate::services::runner_api::{RunnerApi, RunnerError, Verb};
use crate::services::runner_links::RunnerLinks;
use crate::services::runners::{RunnerParts, RunnerService};
use crate::services::tasks::{ArtifactFiles, NoWorkers, TaskParts, TaskService, Thumbnailer};
use crate::services::threads::ThreadService;
use crate::services::transfer::{Roots, TransferParts, TransferService};

#[derive(Debug)]
struct MutableClock(Mutex<Timestamp>);

impl Clock for MutableClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

#[derive(Debug)]
struct NoThumbs;

impl Thumbnailer for NoThumbs {
    fn make<'a>(&'a self, _: &'a Path, _: &'a Path, _: bool) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Err("none".to_owned()) })
    }
}

#[derive(Debug)]
struct FakeHutRunner {
    calls: Mutex<Vec<(String, String, Option<Value>)>>,
    drop_stream: AtomicBool,
    refuse_next_send: AtomicBool,
    turn_seq: AtomicUsize,
    last_answer: Mutex<String>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl FakeHutRunner {
    fn new(drop_stream: bool) -> Self {
        Self {
            calls: Mutex::default(),
            drop_stream: AtomicBool::new(drop_stream),
            refuse_next_send: AtomicBool::new(false),
            turn_seq: AtomicUsize::new(0),
            last_answer: Mutex::new("All fixed on workstation!".to_owned()),
            files: Mutex::default(),
        }
    }

    fn set_last_answer(&self, text: &str) {
        *self.last_answer.lock().unwrap() = text.to_owned();
    }

    fn add_file(&self, path: &str, bytes: &[u8]) {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_owned(), bytes.to_vec());
    }
}

impl RunnerApi for FakeHutRunner {
    fn machines(&self) -> Vec<String> {
        vec!["workstation".to_owned()]
    }

    fn place(&self, _machine: &str) -> String {
        "workstation".to_owned()
    }

    fn address(&self, _machine: &str) -> Option<String> {
        Some("http://127.0.0.1:9999".to_owned())
    }

    fn tokens(&self) -> BoxFuture<'_, BTreeMap<String, String>> {
        Box::pin(async { BTreeMap::new() })
    }

    fn call<'a>(
        &'a self,
        _machine: &'a str,
        verb: Verb,
        path: &'a str,
        body: Option<Value>,
    ) -> BoxFuture<'a, Result<Value, RunnerError>> {
        let method = match verb {
            Verb::Get => "GET",
            Verb::Post => "POST",
            Verb::Put => "PUT",
            Verb::Delete => "DELETE",
        }
        .to_owned();
        let path = path.to_owned();
        self.calls
            .lock()
            .unwrap()
            .push((method.clone(), path.clone(), body.clone()));
        Box::pin(async move {
            match (method.as_str(), path.as_str()) {
                ("GET", "/accounts") => Ok(json!({
                    "accounts": [{ "id": "a1", "name": "Primary", "enabled": true, "loggedIn": true }],
                    "engines": [{ "kind": "claude", "available": true }]
                })),
                ("POST", "/sessions") => {
                    let n = self.turn_seq.fetch_add(1, Ordering::Relaxed) + 1;
                    Ok(json!({ "id": "sess-demo-1", "turn": format!("sess-demo-1:{n}") }))
                }
                ("POST", "/sessions/sess-demo-1/send") => {
                    if self.refuse_next_send.swap(false, Ordering::Relaxed) {
                        return Err(RunnerError::Refused("session expired".to_owned()));
                    }
                    let n = self.turn_seq.fetch_add(1, Ordering::Relaxed) + 1;
                    Ok(json!({ "ok": true, "turn": format!("sess-demo-1:{n}"), "queued": false }))
                }
                ("GET", "/sessions/sess-demo-1") => Ok(json!({
                    "id": "sess-demo-1",
                    "turns": [{
                        "id": "sess-demo-1:1",
                        "outcome": "completed",
                        "last": self.last_answer.lock().unwrap().clone(),
                    }]
                })),
                ("GET", p) if p.starts_with("/files?") => {
                    let wanted = p
                        .split_once('?')
                        .and_then(|(_, q)| {
                            form_urlencoded::parse(q.as_bytes())
                                .find(|(k, _)| k == "path")
                                .map(|(_, v)| v.into_owned())
                        })
                        .unwrap_or_default();
                    if let Some(bytes) = self.files.lock().unwrap().get(&wanted) {
                        Ok(json!({
                            "path": wanted,
                            "size": bytes.len(),
                            "mtime": "2026-02-01T00:00:00Z",
                        }))
                    } else {
                        Err(RunnerError::Refused("no such file".to_owned()))
                    }
                }
                ("GET", p) if p.starts_with("/sessions/sess-demo-1/transcript") => Ok(json!({
                    "events": [
                        { "seq": 1, "turn": "sess-demo-1:1", "kind": "tool", "id": "c-1", "name": "Read", "input": { "file_path": "src/lib.rs" } },
                        { "seq": 2, "turn": "sess-demo-1:1", "kind": "result", "id": "c-1", "error": false, "text": "ok" },
                        { "seq": 3, "turn": "sess-demo-1:1", "kind": "text", "text": "All fixed on workstation!" },
                        { "seq": 4, "turn": "sess-demo-1:1", "kind": "end", "outcome": "completed" }
                    ]
                })),
                _ => Ok(json!({ "ok": true })),
            }
        })
    }

    fn stream<'a>(
        &'a self,
        _machine: &'a str,
        _path: &'a str,
    ) -> BoxFuture<'a, Result<crate::services::runner_api::ByteStream, RunnerError>> {
        let drop_mid = self.drop_stream.swap(false, Ordering::Relaxed);
        Box::pin(async move {
            if drop_mid {
                let s = stream::iter(vec![
                    Ok(Bytes::from(
                        "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"tool\",\"id\":\"c-1\",\"name\":\"Read\",\"input\":{\"file_path\":\"src/lib.rs\"}}}\n\n",
                    )),
                    Err(RunnerError::Unreachable {
                        machine: "workstation".to_owned(),
                        cause: "closed".to_owned(),
                    }),
                ]);
                return Ok(Box::pin(s) as _);
            }
            let secret = ["sk-", "1234567890abcdefghijklmnop"].concat();
            let frames = vec![
                Ok(Bytes::from(format!(
                    "data: {{\"type\":\"step\",\"step\":{{\"turn\":\"sess-demo-1:1\",\"kind\":\"tool\",\"id\":\"c-1\",\"name\":\"Bash\",\"input\":{{\"command\":\"echo {secret}\"}}}}}}\n\n"
                ))),
                Ok(Bytes::from(
                    "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"result\",\"id\":\"c-1\",\"error\":false,\"text\":\"done\"}}\n\n",
                )),
                Ok(Bytes::from(
                    "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"text\",\"text\":\"All fixed on workstation!\"}}\n\n",
                )),
                Ok(Bytes::from(
                    "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"end\",\"outcome\":\"completed\"}}\n\n",
                )),
            ];
            Ok(Box::pin(stream::iter(frames)) as _)
        })
    }

    fn upload<'a>(
        &'a self,
        _machine: &'a str,
        _path: &'a str,
        _file: &'a Path,
    ) -> BoxFuture<'a, Result<Value, RunnerError>> {
        Box::pin(async { Ok(json!({})) })
    }

    fn download<'a>(
        &'a self,
        _machine: &'a str,
        path: &'a str,
        file: &'a Path,
        _limit: u64,
    ) -> BoxFuture<'a, Result<u64, RunnerError>> {
        let wanted = path
            .split_once('?')
            .and_then(|(_, q)| {
                form_urlencoded::parse(q.as_bytes())
                    .find(|(k, _)| k == "path")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        let bytes = self.files.lock().unwrap().get(&wanted).cloned();
        let to = file.to_path_buf();
        Box::pin(async move {
            let Some(bytes) = bytes else {
                return Err(RunnerError::Refused("no such file".to_owned()));
            };
            std::fs::write(&to, &bytes).map_err(|e| RunnerError::Local(e.to_string()))?;
            Ok(bytes.len() as u64)
        })
    }

    fn health<'a>(&'a self, _machine: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

fn setup_tasks(db: &Database, dyn_clock: Arc<dyn Clock>) -> (ActivityLog, TaskService) {
    let activity = ActivityLog::new(db.clone(), Arc::clone(&dyn_clock));
    let plan =
        crate::services::plan::PlanService::new(db.settings(), db.log(), Arc::clone(&dyn_clock));
    let tasks = TaskService::new(TaskParts {
        db: db.clone(),
        clock: dyn_clock,
        zone: jiff::tz::TimeZone::UTC,
        plan,
        activity: activity.clone(),
        files: ArtifactFiles::new(
            None,
            Path::new("/tmp"),
            PathBuf::from("/tmp/thumbs"),
            Arc::new(NoThumbs),
        ),
        workers: Arc::new(NoWorkers),
        task_plans: false,
        stall_after: jiff::SignedDuration::from_hours(1),
    });
    (activity, tasks)
}

fn test_providers(
    db: &Database,
    runners: &RunnerService,
    clock: &Arc<dyn Clock>,
) -> crate::services::providers::ProviderService {
    crate::services::providers::ProviderService::new(crate::services::providers::ProviderParts {
        runners: runners.clone(),
        settings: db.settings(),
        probe: Arc::new(crate::services::agent_provider::NoClaudeProbe),
        clock: Arc::clone(clock),
        accounts: Vec::new(),
        usage: db.usage(),
        pools: db.pools(),
        live_pools: crate::services::pools::LivePools::new(),
        models: None,
    })
}

fn test_compute(
    db: &Database,
    runners: RunnerService,
    clock: &Arc<dyn Clock>,
) -> crate::services::compute::ComputeService {
    let pools = crate::services::pools::PoolService::new(crate::services::pools::PoolParts {
        pools: db.pools(),
        failover_events: db.failover_events(),
        usage: db.usage(),
        settings: db.settings(),
        log: db.log(),
        providers: test_providers(db, &runners, clock),
        live_pools: crate::services::pools::LivePools::new(),
        clock: Arc::clone(clock),
    });
    crate::services::compute::ComputeService::new(crate::services::compute::ComputeParts {
        db: db.clone(),
        providers: test_providers(db, &runners, clock),
        runners,
        pools,
        clock: Arc::clone(clock),
    })
}

async fn setup_huts(
    db: &Database,
    runner: Arc<FakeHutRunner>,
    clock: Arc<MutableClock>,
) -> (RunnerAssistant, RoomTargetService, RoomId, LiveHub) {
    Box::pin(setup_huts_with_uploads(db, runner, clock, None)).await
}

async fn setup_huts_with_uploads(
    db: &Database,
    runner: Arc<FakeHutRunner>,
    clock: Arc<MutableClock>,
    uploads_dir: Option<PathBuf>,
) -> (RunnerAssistant, RoomTargetService, RoomId, LiveHub) {
    let dyn_clock: Arc<dyn Clock> = clock;
    let random: Arc<dyn RandomSource> = Arc::new(OsRandom);
    let api: Arc<dyn RunnerApi> = runner;
    let (activity, tasks) = setup_tasks(db, Arc::clone(&dyn_clock));
    let threads = ThreadService::new(db.threads(), Arc::clone(&dyn_clock), Arc::new(NoCodingApp));
    let transfer_dir = uploads_dir.clone().unwrap_or_else(|| PathBuf::from("/tmp"));
    let transfer = TransferService::new(TransferParts {
        api: Arc::clone(&api),
        pulls: db.pulls(),
        activity: activity.clone(),
        roots: Roots {
            uploads: transfer_dir,
            home: None,
            private: PrivatePaths::default(),
        },
        clock: Arc::clone(&dyn_clock),
        random: Arc::clone(&random),
    });
    let runners = RunnerService::new(RunnerParts {
        api: Arc::clone(&api),
        threads,
        store: db.threads(),
        usage: db.usage(),
        activity,
        transfer: transfer.clone(),
        clock: Arc::clone(&dyn_clock),
        tasks,
    });
    runners.tick_one("workstation").await;
    let (targets, models, execution_tokens, room) =
        setup_pinned_room(db, runners.clone(), &dyn_clock, &random).await;
    let live = LiveHub::default();
    let compute = test_compute(db, runners, &dyn_clock);
    let huts = RunnerAssistant::new(RunnerTurnParts {
        api,
        targets: targets.clone(),
        models,
        execution_tokens,
        transfer,
        settings: db.settings(),
        messages: db.messages(),
        traces: db.message_traces(),
        live: live.clone(),
        private: PrivatePaths::default(),
        clock: Arc::clone(&dyn_clock),
        mcp_url: format!("http://127.0.0.1:8080{}", opensecond_api::paths::MCP_HUT),
    });
    huts.use_compute(compute);
    if let Some(dir) = uploads_dir {
        std::fs::create_dir_all(&dir).unwrap();
        let uploads = crate::services::uploads::UploadService::new(
            db.files(),
            dir,
            PrivatePaths::default(),
            dyn_clock,
            random,
        );
        huts.use_uploads(uploads);
    }
    (huts, targets, room, live)
}

async fn setup_pinned_room(
    db: &Database,
    runners: RunnerService,
    clock: &Arc<dyn Clock>,
    random: &Arc<dyn RandomSource>,
) -> (
    RoomTargetService,
    EmberModels,
    ExecutionTokenRegistry,
    RoomId,
) {
    let machines = MachineService::new(
        db.machines(),
        db.threads(),
        db.usage(),
        runners.clone(),
        Arc::clone(clock),
    );
    let mut catalog = Catalog::default();
    catalog.models.push(CatalogModel {
        provider: Provider::Claude,
        model: "claude-sonnet-4-6".to_owned(),
        label: "Sonnet 4.6".to_owned(),
    });
    let models = EmberModels::new(
        db.settings(),
        db.rooms(),
        db.messages(),
        Arc::clone(clock),
        catalog,
        None,
    );
    let execution_tokens = ExecutionTokenRegistry::new(
        Arc::clone(random),
        Arc::clone(clock),
        db.token_leases(),
        db.rooms(),
    );
    let targets = RoomTargetService::new(RoomTargetParts {
        settings: db.settings(),
        rooms: db.rooms(),
        messages: db.messages(),
        agents: db.agents(),
        family: db.family(),
        spaces: db.spaces(),
        runners,
        links: RunnerLinks::new(),
        machines,
        models: models.clone(),
        execution_tokens: execution_tokens.clone(),
        clock: Arc::clone(clock),
    });
    let room = db.rooms().create("api", clock.now()).await.unwrap().id;
    let target = RoomTargetChange {
        target: Some(RoomTarget::Pinned(PinnedTarget {
            machine: "workstation".into(),
            cwd: "~/api".to_owned(),
            worktree: true,
        })),
        server_once: false,
    };
    targets.change(room, target).await.unwrap();
    (targets, models, execution_tokens, room)
}
