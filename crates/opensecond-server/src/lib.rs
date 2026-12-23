//! The OpenSecond server: the HTTP/SSE API the OpenSecond apps talk to.
//!
//! The binary is a thin `main` over this library: [`serve`] runs the server,
//! [`make_pairing_code`] backs `opensecond-server pair`, [`machine_id`] `opensecond-server id`, and
//! [`link`] `opensecond-server link` and `unlink`. Tests build the same app in-process with
//! [`app::AppState`] and [`app::router`], over a real database.
//!
//! The design is in `docs/adr/0002-rust-server.md`.

use std::future::{Future, IntoFuture as _};
use std::net::SocketAddr;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

pub use http::HttpSetupError;
use opensecond_core::{OsRandom, SystemClock};
use opensecond_db::{Database, DbError};
use tokio::net::TcpListener;

pub mod app;
pub mod archive_imports;
pub mod close_stale;
pub mod config;
mod convert;
pub mod error;
mod extract;
mod http;
pub mod identity;
pub mod link;
pub mod mcp;
pub mod oauth;
pub mod peer;
pub mod plugins;
mod routes;
pub mod sealed;
pub mod services;
mod settings;
pub mod shutdown;
pub mod telemetry;
mod uplink;

pub use routes::{DocumentError, openapi, openapi_json};

/// This server's version: the release's, in a release build (`OPENSECOND_VERSION`), else the
/// crate's. A signed-in device reads it in `GET /api/auth/status`.
pub const VERSION: &str = match option_env!("OPENSECOND_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

use app::{AppState, Dependencies, router};
use config::{
    AuthMode, IdConfig, MacHelperConfig, PairConfig, PairRunnerConfig, PublicUrl, ServeConfig,
    VoiceSettings,
};
use identity::{KeyFileError, Machine};
use services::calendar::{CalendarProvider, HttpMacCalendar, NoCalendar};
use services::calls::{CallTranscriber, CallsConfig, CommandTranscriber, NoTranscriber};
use services::coding_app::McpCodingApp;
use services::dark::DarkModels;
use services::dark::chat_model::{ChatModel, NoChatModel, OpenAiChat};
use services::family::{HttpFamilyDirectory, NoFamily};
use services::live_call::{LiveTranscriber, NoLiveTranscriber, ResidentTranscriber};
use services::mac::{HttpMacHelper, MacHelper, NoMacHelper};
use services::pairing::{CodeMaker, IssuedCode, PairingError, PairingService};
use services::personal::PersonalDependencies;
use services::push::PushSenders;
use services::push::apns::{self, ApnsConfig, HttpApns};
use services::push::fcm::{self, FcmEndpoints, HttpFcm};
use services::recall::{HttpEmbedder, NoEmbedder, RECALL_EVERY};
use services::runner_api::{HttpRunners, RunnerAt};
use services::runners::TICK_EVERY;
use services::threads::POLL_EVERY;
use services::voice::{self, OpenAiConfig, OpenAiVoice, VoiceConfig};

/// How often the tasks' tick runs: paused projects come back, stale asks are checked again.
const TASKS_TICK: Duration = Duration::from_mins(5);

/// How often approvals that are due expire.
const APPROVALS_TICK: Duration = Duration::from_mins(1);

/// How often the connections' lifecycle is looked at (a sign-in state change looks at once):
/// outages acted on, snoozes ended.
const CONNECTIONS_TICK: Duration = Duration::from_mins(1);

/// How long the workers get to end as the server stops: the CLI's grace after `SIGTERM`, then
/// its process group's `SIGKILL` and the wrap-up.
const WORKERS_GRACE: Duration = services::claude::STOP_GRACE.saturating_add(Duration::from_secs(3));

/// Grace period for microkernel plugins to drain hooks and shut down on `SIGTERM`.
const PLUGIN_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Why the server could not run, or a command could not finish.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RunError {
    /// The database failed: it could not be opened or migrated, or a query failed.
    #[error("the database failed")]
    Database(#[from] DbError),
    /// Cold-archiving `import_rows` and `import_files` failed.
    #[error("could not archive import tables")]
    ArchiveImports(#[from] opensecond_db::ArchiveImportsError),
    /// No room has the id or name given.
    #[error("no room is called {0}")]
    NoSuchRoom(String),
    /// The model wasn't set.
    #[error("the model wasn't set: {0}")]
    Model(String),
    /// The relay can't be dialled as configured (its CA file).
    #[error("the relay can't be used: {0}")]
    Relay(String),
    /// The address could not be listened on.
    #[error("cannot listen on {address}")]
    Listen {
        /// The address.
        address: SocketAddr,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
    /// Serving failed.
    #[error("serving failed")]
    Serve(#[source] std::io::Error),
    /// The `OpenAI` bridge couldn't listen on loopback.
    #[error("the OpenAI bridge cannot listen on loopback")]
    Bridge(#[source] std::io::Error),
    /// The `OpenAPI` document could not be written: the server would serve a broken one.
    #[error("cannot write the OpenAPI document")]
    Document(#[from] DocumentError),
    /// A microkernel plugin failed validation, migration, or initialization.
    #[error("plugin initialization failed")]
    Plugin(#[from] opensecond_plugin_sdk::PluginError),
    /// A pairing code could not be made.
    #[error("cannot make a pairing code")]
    Pairing(#[from] PairingError),
    /// A runner pairing code could not be made.
    #[error("cannot make a runner pairing code")]
    RunnerPairing(#[from] services::runner_pairing::RunnerPairingError),
    /// The machine's key couldn't be read.
    #[error(transparent)]
    MachineKey(#[from] KeyFileError),
    /// The server won't serve with the key it found (or none), or couldn't make one.
    #[error(transparent)]
    ServingKey(#[from] identity::ServingKeyError),
    /// The configuration is one the server refuses to serve.
    #[error("cannot serve this configuration")]
    Config(#[from] config::InvalidConfig),
    /// The coding-thread app's client could not be made.
    #[error("cannot set up the coding-thread app's client")]
    CodingApp(#[from] services::coding_app::CodingAppSetupError),
    /// The Mac helper's client could not be made.
    #[error("cannot set up the Mac helper")]
    MacHelper(#[from] services::mac::MacSetupError),
    /// The HTTP client the services share could not be made.
    #[error("cannot set up the HTTP client")]
    Http(#[from] HttpSetupError),
    /// The programs' key file could not be read.
    #[error("cannot read the programs' key from {}", .path.display())]
    ProgramKey {
        /// The file.
        path: std::path::PathBuf,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
    /// The agent's prompt file could not be read.
    #[error("cannot read the agent's prompt file {}", .path.display())]
    AgentPrompt {
        /// The file.
        path: std::path::PathBuf,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
    /// The Mac helper's token file could not be read.
    #[error("cannot read the Mac helper's token from {}", .path.display())]
    MacHelperToken {
        /// The file.
        path: std::path::PathBuf,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
    /// A command's report could not be printed.
    #[error("cannot print the report")]
    Print(#[source] std::io::Error),
    /// Bootstrapping via `--join-primary` failed before serving.
    #[error("failed joining and promoting workspace: {0}")]
    JoinPrimary(String),
}

/// Serves the API as `config` says until `stop` resolves, then lets the assistant's running
/// turns finish for up to `config.drain_timeout` and open requests and streams for up to
/// `config.shutdown_grace`. At start, the turns a restart cut off are answered again
/// ([`services::talk::TalkService::replay`]).
///
/// # Errors
///
/// [`RunError`] when the configuration is refused (report mode with a public URL), the
/// database cannot be opened, the address cannot be listened on, or serving fails.
#[expect(
    clippy::too_many_lines,
    reason = "every background loop the server runs, started and stopped in one place"
)]
pub async fn serve(config: &ServeConfig, stop: impl Future<Output = ()>) -> Result<(), RunError> {
    config.check()?;
    openapi_json()?;
    if config.join_primary.is_some() {
        services::workspace_transfer::run_join_primary(config)
            .await
            .map_err(RunError::JoinPrimary)?;
    }
    let db = Database::connect(&config.database.url).await?;
    let config = &with_removed_accounts(config, &db).await;
    let listener = TcpListener::bind(config.listen)
        .await
        .map_err(|source| RunError::Listen {
            address: config.listen,
            source,
        })?;
    let bridge = match &config.agent.command {
        Some(_) => Some(agent_bridge(config, &db)?),
        None => None,
    };
    let access = bridge
        .as_ref()
        .map(services::agent_provider::bridge::OpenAiBridge::access);
    let state = AppState::new(
        &db,
        dependencies(config, &db, access).await?,
        config.auth_mode,
    );
    state.seed_pools().await?;
    state.migrate_compute().await?;
    if let Err(err) = state.execution_tokens().hydrate_from_db().await {
        tracing::warn!(%err, "failed to hydrate execution token leases");
    }
    if let Err(err) =
        close_stale::reconcile_on_startup(&db, state.tasks().workers(), state.clock().now()).await
    {
        tracing::warn!(%err, "startup stale-run reconciliation failed");
    }
    if let Err(err) = state.delegation().sweep_recovery().await {
        tracing::warn!(%err, "initial delegation recovery sweep failed");
    }
    state.plugins().boot().await?;
    let bridging = bridge.map(|bridge| {
        let stopping = state.stopping().clone();
        tokio::spawn(async move {
            if let Err(error) = bridge.serve(stopping.cancelled_owned()).await {
                tracing::error!(%error, "the OpenAI bridge stopped");
            }
        })
    });
    // Through the relay, when one is set: the uplink, and sealed sessions served with the same
    // router as on TCP.
    let relaying = match &config.relay {
        Some(relay) => sealed::start_with_options(
            &state,
            relay,
            config.relay_ca.as_deref(),
            config.request_timeout,
            config.relay_region.as_deref(),
            config.directory_url.as_deref(),
        )
        .map_err(RunError::Relay)?,
        None => Vec::new(),
    };
    // The paired runners are read before anything reaches a runner or a runner reports.
    state.runner_pairing().load().await?;
    tracing::info!(push = state.push().ready().await, "push services");
    // The coding-thread app's threads are polled by the wake rule, so a followed thread's end
    // wakes Main (a runner session's end wakes its task's project room: TaskService).
    let collecting = state
        .messaging()
        .cloned()
        .map(|messaging| tokio::spawn(messaging.keep_collecting(state.stopping().clone())));
    let polling = tokio::spawn(
        state
            .wake()
            .clone()
            .keep_following(POLL_EVERY, state.stopping().clone()),
    );
    let waking = tokio::spawn(
        state
            .wake()
            .clone()
            .keep_ticking(services::wake::TICK_EVERY, state.stopping().clone()),
    );
    let prepping = state.meeting_prep().cloned().map(|mp| {
        tokio::spawn(mp.keep_ticking(services::meeting_prep::TICK, state.stopping().clone()))
    });
    let ticking = tokio::spawn(
        state
            .tasks()
            .clone()
            .keep_ticking(TASKS_TICK, state.stopping().clone()),
    );
    let indexing = state
        .recall()
        .cloned()
        .map(|recall| tokio::spawn(recall.keep_indexing(RECALL_EVERY, state.stopping().clone())));
    let reviewing = state
        .nightly()
        .cloned()
        .map(|nightly| tokio::spawn(nightly.keep_running(state.stopping().clone())));
    let looking = tokio::spawn(
        state
            .runners()
            .clone()
            .keep_looking(TICK_EVERY, state.stopping().clone()),
    );
    let calls_work = state
        .calls()
        .cloned()
        .map(|calls| tokio::spawn(calls.keep_working(state.stopping().clone())));
    // Connections going out and coming back: the steps waiting on them, their Needs-you items.
    let watching_connections = state.connections().cloned().map(|connections| {
        tokio::spawn(connections.keep_watching(CONNECTIONS_TICK, state.stopping().clone()))
    });
    let working = tokio::spawn(
        state
            .workers()
            .clone()
            .keep_ticking(services::workers::TICK, state.stopping().clone()),
    );
    let expiring = tokio::spawn(
        state
            .approvals()
            .clone()
            .keep_expiring(APPROVALS_TICK, state.stopping().clone()),
    );
    let sweeping_delegations = tokio::spawn(
        state
            .delegation()
            .clone()
            .keep_sweeping(Duration::from_secs(15), state.stopping().clone()),
    );
    let sweeping_leases = tokio::spawn(state.execution_tokens().clone().keep_sweeping_leases(
        mcp::execution_tokens::LEASE_SWEEP_EVERY,
        state.stopping().clone(),
    ));
    let live_ticks = state
        .live_calls()
        .cloned()
        .map(|live_calls| tokio::spawn(live_calls.keep_ticking(state.stopping().clone())));
    let live_activities = tokio::spawn(
        state
            .live_activities()
            .clone()
            .keep_sending(state.stopping().clone()),
    );
    let huts_reconnect = {
        let state = state.clone();
        let stop = state.stopping().clone();
        let mut connected = state.runner_links().on_connect();
        tokio::spawn(async move {
            loop {
                let machine = tokio::select! {
                    () = stop.cancelled() => return,
                    res = connected.recv() => match res {
                        Ok(machine) => machine,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    }
                };
                state.huts().recover_dropped(&machine).await;
                if let Err(error) = state.workers().wake_for_hut(&machine).await {
                    tracing::warn!(%machine, %error, "failed waking hut workers on connect");
                }
                match state.room_targets().rooms_pinned_to(&machine).await {
                    Ok(rooms) => {
                        for room in rooms {
                            if state
                                .rooms()
                                .store()
                                .get(room)
                                .await
                                .ok()
                                .flatten()
                                .is_some_and(|r| r.task.is_some())
                            {
                                continue;
                            }
                            state.talk().drain_waiting(room).await;
                            if let Err(error) = state.wake().nudge(room).await {
                                tracing::warn!(%room, %machine, %error, "failed waking hut room on connect");
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%machine, %error, "failed listing rooms for reconnected hut");
                    }
                }
            }
        })
    };
    // Its first round runs beside start-up, which neither waits for it nor fails with it.
    let keeping_folder = state.chrome().cloned().map(|chrome| {
        tokio::spawn(chrome.keep_folder(services::chrome::FOLDER_EVERY, state.stopping().clone()))
    });
    match listener.local_addr() {
        Ok(address) => tracing::info!(%address, auth_mode = ?config.auth_mode, "listening"),
        Err(error) => tracing::warn!(%error, "listening, on an address the system won't name"),
    }
    if config.auth_mode == AuthMode::Report {
        tracing::warn!(
            listen = %config.listen,
            "auth mode is report: requests without a session are let through and only logged; \
             use it only behind a network that already limits who can connect"
        );
    }
    // Every task owns a bounded Scope (ADR 0045): tasks made before that get theirs now.
    match state.tasks().ensure_all_scopes().await {
        Ok(0) => {}
        Ok(made) => tracing::info!(made, "gave the tasks made before Scopes their own"),
        Err(error) => tracing::error!(%error, "the older tasks' Scopes weren't made"),
    }
    match state.talk().replay().await {
        Ok(0) => {}
        Ok(rooms) => tracing::info!(rooms, "answering again what the last stop cut off"),
        Err(error) => tracing::error!(%error, "the turns the last stop cut off weren't replayed"),
    }
    match state.talk().resume_held().await {
        Ok(0) => {}
        Ok(held) => tracing::info!(held, "queued again what was waiting at the last stop"),
        Err(error) => {
            tracing::error!(%error, "the messages waiting at the last stop weren't queued again");
        }
    }
    let workers = state.workers().clone();
    let served = run(
        listener,
        state,
        config.request_timeout,
        Stopping {
            drain: config.drain_timeout,
            grace: config.shutdown_grace,
        },
        stop,
    )
    .await;
    // Before the tasks are dropped: every worker's process group ends with the server.
    workers.close_all(WORKERS_GRACE).await;
    served.map_err(RunError::Serve)?;
    polling.abort();
    ticking.abort();
    waking.abort();
    if let Some(task) = prepping {
        task.abort();
    }
    if let Some(task) = indexing {
        task.abort();
    }
    if let Some(task) = reviewing {
        task.abort();
    }
    looking.abort();
    if let Some(task) = calls_work {
        task.abort();
    }
    if let Some(task) = watching_connections {
        task.abort();
    }
    if let Some(task) = live_ticks {
        task.abort();
    }
    live_activities.abort();
    if let Some(task) = keeping_folder {
        task.abort();
    }
    expiring.abort();
    sweeping_delegations.abort();
    sweeping_leases.abort();
    working.abort();
    if let Some(task) = collecting {
        task.abort();
    }
    huts_reconnect.abort();
    if let Some(bridging) = bridging {
        bridging.abort();
    }
    for task in relaying {
        task.abort();
    }
    db.close().await?;
    Ok(())
}

/// What `serve` builds the app from: the machine's identity (its key made on first start), the
/// system's clock and randomness, and the push services, secrets directory, Mac helper and
/// coding-thread apps `config` names.
#[expect(
    clippy::too_many_lines,
    reason = "every dependency the configuration names, a line or a few each"
)]
async fn dependencies(
    config: &ServeConfig,
    db: &Database,
    bridge: Option<services::agent_provider::bridge::BridgeAccess>,
) -> Result<Dependencies, RunError> {
    let key = identity::serving_key(
        &config.machine_key.path(&config.database),
        &db.settings(),
        config.new_machine_key,
    )
    .await?;
    let machine = Machine::new(
        key,
        identity::machine_name(config.machine_name.name.as_ref()),
    );
    tracing::info!(id = %machine.id(), name = machine.name().as_str(), "the machine");
    let clock: Arc<dyn opensecond_core::Clock> = Arc::new(SystemClock);
    let http = http::shared_client()?;
    let mut push = PushSenders::default();
    let apns = &config.apns;
    match (&apns.key_id, &apns.team_id, &apns.topic) {
        (Some(key_id), Some(team_id), Some(topic)) => {
            let settings = ApnsConfig {
                key_file: config.secrets_dir.join(apns::KEY_FILE),
                key_id: key_id.clone(),
                team_id: team_id.clone(),
                topic: topic.clone(),
            };
            match HttpApns::new(settings, Arc::clone(&clock)) {
                Ok(sender) => push.apns = Some(Arc::new(sender)),
                Err(error) => tracing::error!(%error, "iPhones get no pushes"),
            }
        }
        (None, None, None) => tracing::info!("APNs is not configured: iPhones get no pushes"),
        _ => tracing::warn!(
            "APNs needs the key id, the team id and the topic: iPhones get no pushes"
        ),
    }
    let account = config.secrets_dir.join(fcm::ACCOUNT_FILE);
    match HttpFcm::new(account, FcmEndpoints::default(), Arc::clone(&clock)) {
        Ok(sender) => push.fcm = Some(Arc::new(sender)),
        Err(error) => tracing::error!(%error, "Android phones get no pushes"),
    }
    let program_key = match &config.tasks.program_key_file {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .map_err(|source| RunError::ProgramKey {
                    path: path.clone(),
                    source,
                })?
                .trim()
                .to_owned(),
        )
        .filter(|key| !key.is_empty()),
        None => None,
    };
    let (assistant, assistant_tasks, ember_models) =
        assistant(config, db, &clock, bridge.as_ref())?;
    let zone = time_zone(config.time_zone.as_deref());
    let voice = Arc::new(openai_voice(config, http.clone()));
    let ember_lite =
        services::ember_lite::EmberLite::new(http.clone(), &config.focus_extractor.lite_url);
    let builtin_ai = services::builtin_ai::BuiltinAi::new(
        &config.focus_extractor,
        &config.secrets_dir,
        &http,
        ember_lite.clone(),
    );
    Ok(Dependencies {
        ember_models,
        agent_permission_override: permission_override(config),
        clock,
        push,
        program_key,
        thumbnailer: Arc::new(services::tasks::Ffmpeg::new(config.tasks.ffmpeg.clone())),
        task_plans: config.tasks.task_plans,
        stall_after: config.tasks.stall_after(),
        schedule: vec![Arc::new(services::scheduled::SystemdTimers)],
        secrets_dir: config.secrets_dir.clone(),
        public_url: config.link_base(),
        mac: mac_helper(&config.mac).await?,
        coding_app: Arc::new(McpCodingApp::new(
            config.coding_app.clone(),
            config.coding_app_tokens.clone(),
        )?),
        assistant,
        assistant_tasks,
        zone: zone.clone(),
        embedder: match &config.recall.embed_url {
            Some(url) => Arc::new(HttpEmbedder::new(
                http.clone(),
                url,
                config.recall.embed_model.clone(),
            )),
            None => Arc::new(NoEmbedder),
        },
        transcripts: config.recall.transcripts.clone(),
        runners: Arc::new(HttpRunners::new(
            http.clone(),
            config
                .runner
                .iter()
                .map(|runner| RunnerAt {
                    name: runner.name.clone(),
                    url: runner.url.clone(),
                })
                .collect(),
            config
                .runner_name
                .iter()
                .map(|name| (name.name.clone(), name.words.clone()))
                .collect(),
            config.runner_tokens.clone(),
        )),
        home: std::env::var_os("HOME").map(std::path::PathBuf::from),
        runner_mcp: config.runner_mcp.clone(),
        local_url: local_url(config, ""),
        // The machine's key, where `OPENSECOND_MACHINE_KEY` puts it instead of beside the database.
        private_files: config
            .private_files()
            .into_iter()
            .chain(config.machine_key.file.clone())
            .collect(),
        personal: PersonalDependencies {
            calendar: mac_calendar(&config.mac, http.clone()).await?,
            call_transcriber: call_transcriber(&config.voice),
            live_transcriber: live_transcriber(&config.voice),
            speech: voice.clone(),
            realtime: voice,
            calls: CallsConfig {
                audio_days: config.voice.call_audio_days,
            },
            voice: VoiceConfig {
                person_labels: config.voice.voice_person_labels.clone(),
            },
            zone,
            ..PersonalDependencies::default()
        },
        messaging: messaging(config, http.clone())?,
        guard: guard_deps(config, db, bridge.as_ref()),
        worker_setup: worker_setup(config, db, bridge.as_ref()),
        browser: browser_engine(&config.browser, http.clone()),
        browser_view: config.browser.view.clone(),
        browser_home: config.browser.home.clone(),
        chrome_extension_zip: config.browser.extension_zip.clone(),
        chrome_url: config.browser.chrome_url.clone(),
        dark: dark_models(config, &http),
        family_directory: match &config.family_directory {
            Some(url) => Arc::new(HttpFamilyDirectory::new(http.clone(), url.clone())),
            None => Arc::new(NoFamily),
        },
        machine: Some(Arc::new(machine)),
        pairing_routes: services::advertise::configured_routes(
            config.listen,
            config.public_url.as_ref(),
        ),
        runner_routes: services::advertise::runner_routes(
            config.listen,
            config.public_url.as_ref(),
        ),
        approvals: approval_deps(config, &http),
        agent_slack: Arc::new(services::agents::slack::HttpAgentSlack::new(
            services::messaging::web::WebClient::new(http.clone()),
            &config.messaging.slack_api,
        )),
        provider_api: Arc::new(services::agent_provider::HttpProviderApi::new(
            services::messaging::web::WebClient::new(http.clone()),
            &config.agent.anthropic_url,
        )),
        claude_probe: Arc::new(services::agent_provider::SystemClaudeProbe::new(
            config.agent.command.clone(),
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
                .map(std::path::PathBuf::from),
        )),
        agent_bridge: bridge,
        connections: services::connections::ConnectionDeps {
            inbound_issuer: config.inbound_issuer.as_ref().map(|issuer| {
                services::connections::inbound::InboundIssuer {
                    issuer: issuer.as_str().trim_end_matches('/').to_owned(),
                    keys: services::connections::inbound::InboundKeys::Discover,
                }
            }),
            ..services::connections::ConnectionDeps::default()
        },
        plugins: plugins::builtin_plugins_reading_with_perceive(
            &builtin_ai,
            config.perceive.to_bootstrap(),
        ),
        builtin_ai: Some(builtin_ai),
        ember_lite,
        machine_key_path: config.machine_key.file.clone(),
        relay_domain: config.relay.as_ref().map(|relay| relay.domain().clone()),
        directory_url: config.directory_url.clone().or_else(|| {
            config
                .relay
                .as_ref()
                .map(services::workspace_transfer::relay_directory_url)
        }),
        hosting: config.hosting.clone(),
        ..Dependencies::default()
    })
}

/// How approvals reach external approvers: Slack's Web API and their apps' webhooks over the
/// shared client, from the public address `config` names (none: the apps only).
fn approval_deps(
    config: &ServeConfig,
    http: &reqwest::Client,
) -> services::approvals::channels::ApprovalDeps {
    use services::approvals::channels::{ApprovalDeps, HttpSlackDm, HttpWebhook};
    let web = services::messaging::web::WebClient::new(http.clone());
    ApprovalDeps {
        slack: Arc::new(HttpSlackDm::new(web.clone(), &config.messaging.slack_api)),
        webhook: Arc::new(HttpWebhook::new(web)),
        public_url: config
            .public_url
            .as_ref()
            .map(|url| url.as_str().to_owned()),
    }
}

/// Where the model provider the server's own agent sessions run on is saved (`PUT
/// /api/agent/provider`): its key in the secrets folder, the rest in the settings; `openai`
/// and `openai-compatible` run through `bridge`.
fn agent_provider(
    config: &ServeConfig,
    db: &Database,
    bridge: Option<&services::agent_provider::bridge::BridgeAccess>,
) -> services::agent_provider::ProviderStore {
    let store = services::agent_provider::ProviderStore::new(
        services::messaging::secrets::Secrets::new(config.secrets_dir.clone()),
        db.settings(),
    );
    match bridge {
        Some(access) => store.with_bridge(access.clone()),
        None => store,
    }
}

/// The `OpenAI` bridge for the agent CLI, listening on loopback. It has a client of its own: the
/// agent's long streams don't hold the pool the other services share.
fn agent_bridge(
    config: &ServeConfig,
    db: &Database,
) -> Result<services::agent_provider::bridge::OpenAiBridge, RunError> {
    use services::agent_provider::bridge::{BridgeParts, OpenAiBridge};
    let bridge = OpenAiBridge::bind(BridgeParts {
        store: agent_provider(config, db, None),
        client: http::shared_client()?,
        random: Arc::new(OsRandom),
    })
    .map_err(RunError::Bridge)?;
    if let Ok(address) = bridge.local_addr() {
        tracing::info!(%address, "the OpenAI bridge listens for the agent CLI");
    }
    Ok(bridge)
}

/// The agent CLI's accounts as the configuration gives them (`ID` or `ID=CONFIG_DIR`), less
/// the ones the person removed from the apps.
fn agent_accounts(config: &ServeConfig) -> Vec<services::claude::AgentAccount> {
    config
        .agent
        .accounts
        .iter()
        .map(|account| account.trim())
        .filter(|account| !account.is_empty())
        .map(|account| match account.split_once('=') {
            Some((id, dir)) => services::claude::AgentAccount {
                id: id.trim().to_owned(),
                config_dir: Some(std::path::PathBuf::from(dir.trim())),
            },
            None => services::claude::AgentAccount {
                id: account.to_owned(),
                config_dir: None,
            },
        })
        .filter(|account| !config.agent.removed.contains(&account.id))
        .collect()
}

/// `config` with the agent accounts the person removed from the apps (kept in the database).
async fn with_removed_accounts(config: &ServeConfig, db: &Database) -> ServeConfig {
    let mut config = config.clone();
    config.agent.removed = match db.settings().removed_agent_accounts().await {
        Ok(list) => list,
        Err(error) => {
            tracing::warn!(%error, "the removed agent accounts could not be read");
            Vec::new()
        }
    };
    config
}

/// The server's own address, as a session on this machine reaches it, at `path`.
fn local_url(config: &ServeConfig, path: &str) -> String {
    let host = if config.listen.ip().is_unspecified() {
        std::net::IpAddr::from([127, 0, 0, 1])
    } else {
        config.listen.ip()
    };
    format!(
        "http://{}{path}",
        SocketAddr::new(host, config.listen.port())
    )
}

/// How the workers run: with the agent CLI when it is configured (none otherwise), and the
/// ultra runs' caps.
fn worker_setup(
    config: &ServeConfig,
    db: &Database,
    bridge: Option<&services::agent_provider::bridge::BridgeAccess>,
) -> app::WorkerSetup {
    let workers = &config.workers;
    let acp = acp_workers(config);
    let runtime = config
        .agent
        .command
        .as_ref()
        .map(|command| services::workers::WorkerRuntime {
            spawner: Arc::new(services::claude::ProcessSpawner::default()),
            config: services::claude::worker::WorkerConfig {
                command: command.clone(),
                args: config
                    .agent
                    .args
                    .as_deref()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                // A worker model of the ACP agent's is the ACP workers' default, never the CLI's.
                model: workers
                    .worker_model
                    .clone()
                    .filter(|model| acp.as_ref().is_none_or(|acp| !acp.config.runs(model)))
                    .or_else(|| config.agent.model.clone()),
                permission_mode: permission_override(config),
                accounts: agent_accounts(config),
                mcp_url: local_url(config, opensecond_api::paths::MCP_WORKER),
                gate_url: local_url(config, opensecond_api::paths::ULTRA_GATE),
                workdir: config.agent.workdir.clone(),
                provider: Some(agent_provider(config, db, bridge)),
            },
        });
    app::WorkerSetup {
        runtime,
        acp,
        limits: opensecond_core::ultra::Limits {
            parallel: workers.ultra_parallel,
            budget: workers.ultra_budget,
            ask_tokens: workers.ultra_ask_tokens,
            ask_agents: workers.ultra_ask_agents,
        },
        lane_machine: workers.lane_runner.clone(),
        max_working: workers.worker_max,
    }
}

/// The ACP agent workers on its models run on, when `config` names one: its arguments
/// without the one that skips its permission prompts (each is the server's to answer), its
/// models, and the workers' model when it is one of them.
fn acp_workers(config: &ServeConfig) -> Option<services::acp::worker::AcpWorkers> {
    let agent = &config.agent;
    let command = agent.acp_command.as_ref()?;
    let mut models: Vec<String> = agent.acp_model.iter().cloned().collect();
    for model in agent.acp_models.iter().filter_map(|m| m.split('=').next()) {
        let model = model.trim();
        if !model.is_empty() && !models.iter().any(|known| known == model) {
            models.push(model.to_owned());
        }
    }
    let mut acp = services::acp::worker::AcpWorkerConfig {
        command: command.clone(),
        args: agent
            .acp_args
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
        models,
        worker_model: None,
        mcp_url: local_url(config, opensecond_api::paths::MCP_WORKER),
        workdir: agent.workdir.clone(),
        permission_mode: permission_override(config),
    };
    acp.worker_model = config
        .workers
        .worker_model
        .clone()
        .filter(|model| acp.runs(model));
    Some(services::acp::worker::AcpWorkers {
        spawner: Arc::new(services::claude::ProcessSpawner::default()),
        config: acp,
    })
}

/// The guard rails' setup: the repositories always let through, the people messaged without
/// an OK per text, and the ask guard's judge (the agent CLI, unless turned off).
fn guard_deps(
    config: &ServeConfig,
    db: &Database,
    bridge: Option<&services::agent_provider::bridge::BridgeAccess>,
) -> app::GuardDeps {
    let workers = &config.workers;
    let judge: Arc<dyn services::guard::Judge> = match &config.agent.command {
        Some(_) if workers.ask_guard_model.as_deref() == Some("off") => {
            Arc::new(services::guard::NoJudge)
        }
        Some(command) => {
            let accounts = agent_accounts(config);
            let judge = services::claude::judge::CliJudge::new(
                Arc::new(services::claude::ProcessSpawner::default()),
                command.clone(),
                workers
                    .ask_guard_model
                    .clone()
                    .or_else(|| config.agent.model.clone()),
                accounts.iter().find_map(|a| a.config_dir.clone()),
            );
            // As the sessions: the saved provider only while no account is configured.
            Arc::new(if accounts.is_empty() {
                judge.with_provider(agent_provider(config, db, bridge))
            } else {
                judge
            })
        }
        None => Arc::new(services::guard::NoJudge),
    };
    app::GuardDeps {
        config: services::guard::GuardConfig {
            always_merge: workers
                .always_merge
                .iter()
                .map(|r| r.trim().to_owned())
                .filter(|r| !r.is_empty())
                .collect(),
            send_without_ok: workers.send_without_ok.clone(),
            home: std::env::var_os("HOME").map(std::path::PathBuf::from),
        },
        judge,
        remotes: Arc::new(services::guard::GitRemotes),
    }
}

/// The assistant, and its background tasks.
type Runtime = (
    Arc<dyn services::talk::Assistant>,
    Arc<dyn services::workers_view::AssistantTasks>,
    Option<services::ember_model::EmberModels>,
);

fn permission_override(config: &ServeConfig) -> Option<String> {
    services::agent_permissions::normalize_override(config.agent.permission_mode.as_deref())
        .map(str::to_owned)
}

/// The assistant `config` names, with its background tasks: the agent CLI's sessions, or the
/// silent one (no tasks) without a command.
fn assistant(
    config: &ServeConfig,
    db: &Database,
    clock: &Arc<dyn opensecond_core::Clock>,
    bridge: Option<&services::agent_provider::bridge::BridgeAccess>,
) -> Result<Runtime, RunError> {
    let agent = &config.agent;
    let Some(command) = &agent.command else {
        tracing::info!("no agent command is configured: the assistant answers nothing");
        return Ok((
            Arc::new(services::talk::Silent),
            Arc::new(services::workers_view::NoWorkers),
            None,
        ));
    };
    let prompt = match &agent.prompt_file {
        Some(path) => {
            Some(
                std::fs::read_to_string(path).map_err(|source| RunError::AgentPrompt {
                    path: path.clone(),
                    source,
                })?,
            )
        }
        None => None,
    };
    let accounts = agent_accounts(config);
    let mcp_url = local_url(config, opensecond_api::paths::MCP_ROOM);
    let settings = services::claude::ClaudeConfig {
        command: command.clone(),
        args: agent
            .args
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
        model: agent.model.clone(),
        workdir: agent.workdir.clone(),
        permission_mode: permission_override(config),
        accounts,
        mcp_url,
        prompt,
        max_sessions: agent.max_sessions,
        task_plans: config.tasks.task_plans,
    };
    tracing::info!(command = %command.display(), "the assistant runs the agent CLI");
    let runtime = Arc::new(
        services::claude::ClaudeAssistant::new(
            settings,
            Arc::new(services::claude::ProcessSpawner::default()),
            db.settings(),
            db.rooms(),
            Arc::clone(clock),
        )
        .with_jobs(services::plan::PlanService::new(
            db.settings(),
            db.log(),
            Arc::clone(clock),
        ))
        .with_rules(services::learning::build_learning_service(
            db.corrections(),
            db.settings(),
            db.conversation(),
            Arc::clone(clock),
        ))
        .with_profile(services::profile::build_profile_service(
            services::facts::build_fact_service(
                services::facts::FactService::folder_beside(db.path()),
                Arc::clone(clock),
                db.events(),
                None,
            ),
            db.projects(),
            Arc::clone(clock),
            time_zone(config.time_zone.as_deref()),
        ))
        .with_usage(db.usage())
        .with_ledger(db.prefix_ledger())
        .with_provider(agent_provider(config, db, bridge))
        .with_agents(services::claude::AgentRooms::new(
            db.agents(),
            config.secrets_dir.clone(),
            db.path().parent().map_or_else(
                || std::path::PathBuf::from("."),
                std::path::Path::to_path_buf,
            ),
        )),
    );
    let (answers, models) = switch(config, db, clock, &runtime);
    Ok((answers, runtime as _, Some(models)))
}

/// The assistant that answers each room on its model, over the agent CLI's `runtime` and the
/// ACP agent `config` names, and the model settings it reads.
fn switch(
    config: &ServeConfig,
    db: &Database,
    clock: &Arc<dyn opensecond_core::Clock>,
    runtime: &Arc<services::claude::ClaudeAssistant>,
) -> (
    Arc<dyn services::talk::Assistant>,
    services::ember_model::EmberModels,
) {
    let models = services::ember_model::EmberModels::new(
        db.settings(),
        db.rooms(),
        db.messages(),
        Arc::clone(clock),
        catalog(&config.agent),
        Some(Arc::clone(runtime)),
    );
    let answers = Arc::new(services::acp::engine::EngineSwitch::new(
        Arc::clone(runtime),
        acp_assistant(config, db, clock),
        models.clone(),
    ));
    (answers, models)
}

/// The ACP agent the rooms on a Gemini model run on, when `config` names one.
fn acp_assistant(
    config: &ServeConfig,
    db: &Database,
    clock: &Arc<dyn opensecond_core::Clock>,
) -> Option<Arc<services::acp::AcpAssistant>> {
    let agent = &config.agent;
    agent.acp_command.as_ref().map(|command| {
        tracing::info!(command = %command.display(), "rooms can run on the ACP agent");
        Arc::new(services::acp::AcpAssistant::new(
            services::acp::AcpConfig {
                command: command.clone(),
                args: agent
                    .acp_args
                    .as_deref()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                model: agent.acp_model.clone(),
                workdir: agent.workdir.clone(),
                mcp_url: local_url(config, opensecond_api::paths::MCP_ROOM),
                max_sessions: agent.max_sessions,
            },
            Arc::new(services::claude::ProcessSpawner::default()),
            db.settings(),
            Arc::clone(clock),
        ))
    })
}

/// The models the ember can be given, as `agent` configures them: the agent CLI's (Claude, on
/// its accounts), then the ACP agent's (Gemini, on its plan) when one is configured.
fn catalog(agent: &config::AgentSettings) -> services::ember_model::Catalog {
    use services::ember_model::Provider;
    let listed = |models: &[String], first: Option<&String>| {
        let mut all: Vec<String> = first.into_iter().cloned().collect();
        all.extend(
            models
                .iter()
                .map(|m| m.trim().to_owned())
                .filter(|m| !m.is_empty()),
        );
        all
    };
    let accounts: Vec<String> = agent
        .accounts
        .iter()
        .filter_map(|account| account.split('=').next())
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
        .collect();
    let mut catalog = services::ember_model::Catalog::default().with(
        Provider::Claude,
        &listed(&agent.models, agent.model.as_ref()),
        accounts,
    );
    if agent.acp_command.is_some() {
        catalog = catalog.with(
            Provider::Gemini,
            &listed(&agent.acp_models, agent.acp_model.as_ref()),
            agent.acp_plan.iter().cloned().collect(),
        );
    }
    catalog
}

/// `opensecond-server model`: sets the model `config` names (for every room, or one), then gives
/// each room's: its name, its model's name, and whether it is the room's own.
///
/// # Errors
///
/// [`RunError`] when the database failed, the model isn't configured, or no room is called
/// `config.room`.
pub async fn set_model(
    config: &config::ModelConfig,
) -> Result<Vec<(String, String, bool)>, RunError> {
    use services::ember_model::{ModelChoice, Provider};
    let db = Database::open_existing(&config.database.url).await?;
    let models = services::ember_model::EmberModels::new(
        db.settings(),
        db.rooms(),
        db.messages(),
        Arc::new(SystemClock),
        catalog(&config.agent),
        None,
    );
    let refused = |error: services::ember_model::ModelError| RunError::Model(error.to_string());
    if let Some(provider) = config.provider.map(Provider::from) {
        let model = match &config.chosen {
            Some(model) => model.clone(),
            None => models
                .options()
                .into_iter()
                .find(|option| option.provider == provider)
                .map(|option| option.model)
                .ok_or_else(|| {
                    RunError::Model(format!("no {} model is configured", provider.as_str()))
                })?,
        };
        let choice = ModelChoice {
            provider,
            model,
            account: config.account.clone(),
        };
        match &config.room {
            Some(wanted) => {
                let rooms = db.rooms().list().await?;
                let room = rooms
                    .iter()
                    .find(|room| {
                        room.id.to_string() == *wanted || room.name.eq_ignore_ascii_case(wanted)
                    })
                    .ok_or_else(|| RunError::NoSuchRoom(wanted.clone()))?;
                models
                    .set_room_target(room.id, &choice)
                    .await
                    .map_err(refused)?;
            }
            None if config.all => {
                models.set_all(&choice).await.map_err(refused)?;
            }
            None => {
                models.set_default(&choice).await.map_err(refused)?;
            }
        }
    }
    let rooms = models.room_statuses().await.map_err(refused)?;
    db.close().await?;
    Ok(rooms
        .into_iter()
        .map(|room| (room.name, room.label, room.own.is_some()))
        .collect())
}

/// The time zone `name` names, or the system's (also when `name` is not one).
fn time_zone(name: Option<&str>) -> jiff::tz::TimeZone {
    match name {
        Some(name) => jiff::tz::TimeZone::get(name).unwrap_or_else(|error| {
            tracing::warn!(name, %error, "not a time zone: using the system's");
            jiff::tz::TimeZone::system()
        }),
        None => jiff::tz::TimeZone::system(),
    }
}

/// The messaging services `config` sets up: Slack's and Google's APIs, speech to text, the
/// Mac helper's message routes and the WhatsApp daemon, each over HTTPS. The tasks are the
/// server's own, and the guard rails' OKs take the place of the `SendOks` stand-in (see
/// `services::messaging::hooks`).
fn messaging(
    config: &ServeConfig,
    http: reqwest::Client,
) -> Result<services::messaging::MessagingDeps, RunError> {
    use services::messaging::{
        MessagingDeps, gmail::HttpGoogle, mac::HttpMacMessages, secrets::Secrets, slack::HttpSlack,
        voice_notes::OpenAiTranscriber, whatsapp::HttpWaDaemon,
    };
    let settings = &config.messaging;
    let web = services::messaging::web::WebClient::new(http);
    let secrets = Secrets::new(config.secrets_dir.clone());
    let mut deps = MessagingDeps {
        slack: Arc::new(HttpSlack::new(web.clone(), &settings.slack_api)),
        google: Arc::new(HttpGoogle::new(web.clone(), settings.gmail_api.as_deref())),
        transcriber: Arc::new(OpenAiTranscriber::new(
            web.clone(),
            // Voice notes go to the same speech provider and model as dictation.
            &config.voice.openai_url,
            &config.voice.transcribe_model,
            secrets.clone(),
        )),
        gmail_callback: settings.gmail_callback.clone(),
        wake_name: settings.whatsapp_name.clone(),
        owner_phone: settings.whatsapp_owner.clone(),
        owner_name: settings.owner_name.clone(),
        assistant_phone: settings.whatsapp_phone.clone(),
        voice_max_seconds: settings.voice_max_seconds,
        ..MessagingDeps::default()
    };
    if let (Some(url), Some(path)) = (&config.mac.url, &config.mac.token_file) {
        let token = std::fs::read_to_string(path).map_err(|source| RunError::MacHelperToken {
            path: path.clone(),
            source,
        })?;
        deps.mac = Arc::new(HttpMacMessages::new(
            web.clone(),
            url.as_str(),
            token.trim().to_owned(),
        ));
    }
    if let Some(url) = &settings.whatsapp_url {
        deps.wa_daemon = Arc::new(HttpWaDaemon::new(web, url, secrets));
    }
    Ok(deps)
}

/// The browser `config` names (over the `DevTools` protocol), or none, reached with `http`.
fn browser_engine(
    config: &config::BrowserConfig,
    http: reqwest::Client,
) -> Arc<dyn services::browser::engine::BrowserEngine> {
    match &config.cdp {
        Some(address) => {
            tracing::info!(%address, "the assistant's browser");
            services::browser::cdp::CdpEngine::new(
                services::browser::cdp::DirectLink::new(http, address),
                true,
            )
        }
        None => Arc::new(services::browser::engine::NoBrowser),
    }
}

/// The off-the-record room's models `config` names: the cloud one (or none) and a local one
/// tried first.
fn dark_models(config: &ServeConfig, http: &reqwest::Client) -> DarkModels {
    let side = &config.side_models;
    let secrets = &config.secrets_dir;
    let made = |url: &str, key: &str| OpenAiChat::new(http.clone(), url, Some(secrets.join(key)));
    let cloud: Arc<dyn ChatModel> = side
        .dark_url
        .as_deref()
        .map(|url| made(url, config::DARK_MODEL_KEY))
        .map_or_else(
            || Arc::new(NoChatModel) as Arc<dyn ChatModel>,
            |model| match &side.dark_model {
                Some(id) => Arc::new(model.with_model(id.clone())),
                None => Arc::new(model),
            },
        );
    let local = side
        .dark_local_url
        .as_deref()
        .map(|url| made(url, config::DARK_LOCAL_KEY))
        .map(|model| {
            (
                Arc::new(model.with_health_check()) as Arc<dyn ChatModel>,
                side.dark_local_label.clone(),
            )
        });
    DarkModels {
        cloud,
        cloud_label: side.dark_label.clone(),
        local,
    }
}

/// The Mac helper `config` names, or none.
async fn mac_helper(config: &MacHelperConfig) -> Result<Arc<dyn MacHelper>, RunError> {
    let (Some(url), Some(path)) = (&config.url, &config.token_file) else {
        return Ok(Arc::new(NoMacHelper));
    };
    let token =
        tokio::fs::read_to_string(path)
            .await
            .map_err(|source| RunError::MacHelperToken {
                path: path.clone(),
                source,
            })?;
    let helper = HttpMacHelper::new(url.clone(), token.trim().to_owned())?;
    tracing::info!(url = url.as_str(), "the Mac helper is set up");
    Ok(Arc::new(helper))
}

/// The calendar through the Mac helper `config` names, or none, reached with `http`.
async fn mac_calendar(
    config: &MacHelperConfig,
    http: reqwest::Client,
) -> Result<Arc<dyn CalendarProvider>, RunError> {
    let (Some(url), Some(path)) = (&config.url, &config.token_file) else {
        return Ok(Arc::new(NoCalendar));
    };
    let token =
        tokio::fs::read_to_string(path)
            .await
            .map_err(|source| RunError::MacHelperToken {
                path: path.clone(),
                source,
            })?;
    Ok(Arc::new(HttpMacCalendar::new(
        http,
        url.clone(),
        token.trim().to_owned(),
    )))
}

/// The call transcriber `config` names, or none.
fn call_transcriber(config: &VoiceSettings) -> Arc<dyn CallTranscriber> {
    if let Some(program) = &config.call_transcriber {
        Arc::new(CommandTranscriber::new(
            program.clone(),
            Duration::from_secs(config.call_transcribe_minutes.saturating_mul(60)),
        ))
    } else {
        tracing::info!("no call transcriber is set up: recorded calls are kept untranscribed");
        Arc::new(NoTranscriber)
    }
}

/// The live transcriber over the call transcriber `config` names, or none.
fn live_transcriber(config: &VoiceSettings) -> Arc<dyn LiveTranscriber> {
    match &config.call_transcriber {
        Some(program) => Arc::new(ResidentTranscriber::new(program.clone())),
        None => Arc::new(NoLiveTranscriber),
    }
}

/// The speech provider, with its key in the secrets directory.
fn openai_voice(config: &ServeConfig, http: reqwest::Client) -> OpenAiVoice {
    OpenAiVoice::new(
        OpenAiConfig {
            url: config.voice.openai_url.trim_end_matches('/').to_owned(),
            key_file: config.secrets_dir.join(voice::KEY_FILE),
            voice_model: config.voice.voice_model.clone(),
            transcribe_model: config.voice.transcribe_model.clone(),
            voice: config.voice.voice.clone(),
        },
        http,
    )
}

/// How long a shutdown waits, and for what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopping {
    /// How long the assistant's running turns get to finish first, while the server still
    /// answers requests ([`services::talk::TalkService::drain`]).
    pub drain: Duration,
    /// How long open connections and the turns still running then get, together, once
    /// long-lived responses are told to end.
    pub grace: Duration,
}

/// Serves `state`'s app on `listener` until `stop` resolves; then drains: the server goes on
/// answering requests while no new turn starts and the running ones get up to
/// `stopping.drain` to finish ([`services::talk::TalkService::drain`]). Then it tells
/// long-lived responses to end ([`AppState::stopping`]), gives open connections and the turns
/// still running, together, up to `stopping.grace`, and waits for the assistant to close what
/// it keeps running ([`services::talk::Assistant::close_all`]).
///
/// # Errors
///
/// The I/O error that stopped the server, if one did.
pub async fn run(
    listener: TcpListener,
    state: AppState,
    request_timeout: Duration,
    stopping_for: Stopping,
    stop: impl Future<Output = ()>,
) -> std::io::Result<()> {
    let Stopping { drain, grace } = stopping_for;
    let stopping = state.stopping().clone();
    let talk = state.talk().clone();
    let plugins = state.plugins().clone();
    drop(tokio::spawn(state.lag().clone().probe(stopping.clone())));
    // The requests of this TCP listener, and only they, are marked as direct TCP, with the
    // local address that accepted each connection.
    let app =
        router(state, request_timeout).layer(axum::middleware::map_request(peer::mark_direct));
    let mut server = pin!(
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<peer::Accepted>()
        )
        .with_graceful_shutdown(stopping.clone().cancelled_owned())
        .into_future()
    );
    tokio::select! {
        result = &mut server => return result,
        () = stop => talk.drain(),
    }
    if talk.busy_anywhere() {
        tracing::info!(
            ?drain,
            "letting the running turns finish; new messages are answered after the restart"
        );
    }
    tokio::select! {
        result = &mut server => return result,
        _ = talk.drained(drain) => stopping.cancel(),
    }
    let deadline = tokio::time::Instant::now() + grace;
    let drained = if let Ok(result) = tokio::time::timeout_at(deadline, server).await {
        result
    } else {
        tracing::warn!(
            ?grace,
            "connections still open after the grace period; stopping anyway"
        );
        Ok(())
    };
    talk.finish(deadline.saturating_duration_since(tokio::time::Instant::now()))
        .await;
    // The sessions kept between turns get their own grace to exit (the agent CLI's).
    talk.assistant().close_all().await;
    plugins.shutdown(PLUGIN_SHUTDOWN_GRACE).await;
    drained
}

/// A pairing code made on the command line, and its pairing link.
#[derive(Debug)]
pub struct CommandLineCode {
    /// The code, and when it stops working.
    pub issued: IssuedCode,
    /// The machine the code pairs with: its key's id.
    pub machine: opensecond_identity::MachineId,
    /// The link that carries it, the machine's id and the configured routes; or why there is
    /// none (routes too long for a QR code), when the code still works typed.
    pub link: Result<opensecond_identity::PairingLink, opensecond_identity::PairingLinkError>,
}

impl CommandLineCode {
    /// The code as `opensecond-server pair --json` prints it, for a program on this machine to
    /// read (the desktop app pairing with the server it started): `code` as shown
    /// (`ABCD-EFGH`), `expiresAt` (RFC 3339), `machine` (the machine's id), `database` (the
    /// file the code was made in) and `link` (the pairing link, or `null` when there is none).
    #[must_use]
    pub fn to_json(&self, database: &opensecond_db::DatabaseUrl) -> serde_json::Value {
        serde_json::json!({
            "code": self.issued.code.to_string(),
            "expiresAt": self.issued.expires_at.to_string(),
            "machine": self.machine.to_string(),
            "database": database.path().display().to_string(),
            "link": self.link.as_ref().ok().map(opensecond_identity::PairingLink::to_url),
        })
    }
}

/// `link` as a QR code drawn in a terminal, two rows of modules to a line of half blocks, with
/// its quiet zone. It is dark on light, as scanners expect: with `colors`, each line sets a
/// white background and black foreground itself (ANSI), so it scans on dark and light themes
/// alike; without (the output isn't a terminal), dark modules are full blocks on the
/// background.
///
/// # Errors
///
/// [`qrcode::types::QrError`] when the link doesn't fit a QR code (it always does: a link is
/// at most 2,000 characters).
pub fn terminal_qr(
    link: &opensecond_identity::PairingLink,
    colors: bool,
) -> Result<String, qrcode::types::QrError> {
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::with_error_correction_level(link.to_url(), qrcode::EcLevel::L)?;
    let drawn = code
        .render::<Dense1x2>()
        .dark_color(Dense1x2::Dark)
        .light_color(Dense1x2::Light)
        .quiet_zone(true)
        .build();
    if !colors {
        return Ok(drawn);
    }
    Ok(drawn
        .lines()
        .map(|line| format!("\x1b[30;47m{line}\x1b[0m"))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Makes a one-time pairing code in the server's database, which `config` names, for
/// `opensecond-server pair`, with its pairing link: the machine's id, and the routes the
/// configuration gives (the listen address when other devices can reach it, and the public
/// URL; ADR 0007, section 2).
///
/// The database has to exist already, with its schema up to date: a code made in a new, empty
/// database (the server's configuration missed, or another directory) would be one the server
/// does not know, and migrating from here would change the schema under a running server.
///
/// # Errors
///
/// [`RunError::Database`] (also when there is no database there, or it needs migrating),
/// [`RunError::MachineKey`] or [`RunError::Pairing`]. A link that can't be made doesn't stop
/// the code: [`CommandLineCode::link`] says why.
pub async fn make_pairing_code(config: &PairConfig) -> Result<CommandLineCode, RunError> {
    let db = Database::open_existing(&config.database.url).await?;
    let key = identity::existing_key(&config.machine_key.path(&config.database))?;
    let machine = Machine::new(key, identity::machine_name(None));
    let pairing = PairingService::new(db.pairing(), Arc::new(SystemClock), Arc::new(OsRandom));
    let issued = pairing.new_code(CodeMaker::CommandLine).await?;
    db.close().await?;
    let routes = services::advertise::configured_routes(config.listen, config.public_url.as_ref());
    let link = machine.pairing_link(&issued.code.to_string(), &routes);
    Ok(CommandLineCode {
        issued,
        machine: machine.id(),
        link,
    })
}

/// A one-time code for a new runner, as `opensecond-server pair-runner` prints it: the code, the
/// server's address the runner is to use, and the lines that install and pair a runner.
#[derive(Debug)]
pub struct RunnerCodeLines {
    /// The code and when it stops working.
    pub issued: IssuedCode,
    /// The server's address in the lines.
    pub server: services::runner_install::ServerAddress,
    /// The lines.
    pub install: opensecond_api::runner::pairing::RunnerInstall,
}

impl RunnerCodeLines {
    /// The code as `pair-runner --json` prints it: the fields `POST /api/runners/codes`
    /// answers (`code`, `expiresAt`, `server`, `reachable`, `install`).
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "code": self.issued.code.to_string(),
            "expiresAt": self.issued.expires_at.to_string(),
            "server": self.server.url,
            "reachable": self.server.reachable,
            "install": self.install,
        })
    }
}

/// A one-time code for a new runner, for `opensecond-server pair-runner`: made in the database
/// `config` names, as `POST /api/runners/codes` makes one, so the server that serves the
/// database takes it, with the address the runner is to use (`--server`, else the public URL
/// or the listen address when another machine can reach them) and the lines that install it.
///
/// # Errors
///
/// [`RunError::Database`] (also when there is no database there, or it needs migrating) or
/// [`RunError::RunnerPairing`].
pub async fn make_runner_code(config: &PairRunnerConfig) -> Result<RunnerCodeLines, RunError> {
    let db = Database::open_existing(&config.database.url).await?;
    let own = config.public_url.as_ref().map_or_else(
        || format!("http://{}", config.listen),
        |url| url.as_str().to_owned(),
    );
    let pairing = services::runner_pairing::RunnerPairingService::new(
        services::runner_pairing::RunnerPairingParts {
            paired: services::paired_runners::PairedRunners::new(db.paired_runners()),
            configured: Arc::new(services::runner_api::NoRunners),
            links: services::runner_links::RunnerLinks::new(),
            clock: Arc::new(SystemClock),
            random: Arc::new(OsRandom),
            advertised: services::advertise::runner_routes(
                config.listen,
                config.public_url.as_ref(),
            ),
            own,
        },
    );
    let server = pairing.address(config.server.as_ref().map(PublicUrl::as_str), None);
    let issued = pairing.new_code(CodeMaker::CommandLine).await?;
    db.close().await?;
    let install = services::runner_install::install_lines(
        &server.url,
        &issued.code.to_string(),
        services::runner_install::RELEASE_VERSION,
    );
    Ok(RunnerCodeLines {
        issued,
        server,
        install,
    })
}

/// This machine's id, for `opensecond-server id`: from its key beside the database `config` names
/// (the server makes it when it first serves the database).
///
/// # Errors
///
/// [`RunError::MachineKey`] when there is no key, or it can't be read.
pub fn machine_id(config: &IdConfig) -> Result<opensecond_identity::MachineId, RunError> {
    let key = identity::existing_key(&config.machine_key.path(&config.database))?;
    Ok(key.machine_id())
}
