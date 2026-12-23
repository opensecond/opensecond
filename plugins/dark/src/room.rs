//! The off-the-record room service: isolated persistence, local-first routing with policy
//! controls, and streaming reply orchestration. Zero room/chat rows, zero events, zero memory,
//! zero tools, and zero logged content.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use opensecond_api::dark::{DarkEvent, DarkRoom};
use opensecond_core::Clock;
use opensecond_core::dark::{self, DarkRole};
use opensecond_plugin_sdk::DarkStatusSnapshot;
use serde_json::{Map, Value};
use tokio::sync::{OnceCell, mpsc};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::chat_model::{
    ChatLine, ChatModel, ChatModelError, ChatPiece, ChatReply, ChatRequest, ChatRole, NoChatModel,
};
use crate::host::{DarkLineRecord, DarkLineStore, DarkStoreError, DarkStoreOpener};
use crate::orchestration;
use crate::service::DarkPluginService;

/// The models the room talks with: a cloud one, and a local one tried first if there is one.
#[derive(Clone, Debug)]
pub struct DarkModels {
    /// The cloud model.
    pub cloud: Arc<dyn ChatModel>,
    /// Its name, as the room shows it.
    pub cloud_label: String,
    /// A local model tried first, and its name.
    pub local: Option<(Arc<dyn ChatModel>, String)>,
}

impl Default for DarkModels {
    /// No model.
    fn default() -> Self {
        Self {
            cloud: Arc::new(NoChatModel),
            cloud_label: "no model".to_owned(),
            local: None,
        }
    }
}

/// Why the room did not do what was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DarkError {
    /// The message is blank.
    #[error("Say something.")]
    Blank,
    /// A reply is still being written.
    #[error("A reply is still being written.")]
    Busy,
    /// The room's database failed.
    #[error("database error")]
    Store(#[from] DarkStoreError),
}

/// The off-the-record room runtime service owned by [`crate::DarkPlugin`].
#[derive(Clone, Debug)]
pub struct DarkService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    opener: Arc<dyn DarkStoreOpener>,
    store: OnceCell<Arc<dyn DarkLineStore>>,
    clock: Arc<dyn Clock>,
    models: DarkModels,
    busy: AtomicBool,
    stopping: CancellationToken,
    tracker: TaskTracker,
    policy: DarkPluginService,
}

impl DarkService {
    /// Creates a Dark Room service backed by `opener` and talking with `models`, using default
    /// in-memory routing policy when no plugin coordinator is attached.
    #[must_use]
    pub fn new(
        opener: Arc<dyn DarkStoreOpener>,
        clock: Arc<dyn Clock>,
        models: DarkModels,
        stopping: CancellationToken,
    ) -> Self {
        Self::with_policy(opener, clock, models, stopping, DarkPluginService::new())
    }

    /// Creates a Dark Room service backed by `opener`, talking with `models`, and governed by
    /// the plugin's live `policy` coordinator.
    #[must_use]
    pub(crate) fn with_policy(
        opener: Arc<dyn DarkStoreOpener>,
        clock: Arc<dyn Clock>,
        models: DarkModels,
        stopping: CancellationToken,
        policy: DarkPluginService,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                opener,
                store: OnceCell::new(),
                clock,
                models,
                busy: AtomicBool::new(false),
                stopping,
                tracker: TaskTracker::new(),
                policy,
            }),
        }
    }

    /// Returns strictly non-sensitive routing and disk-existence metadata WITHOUT opening
    /// `dark.db` or reading any chat lines.
    #[must_use]
    pub fn status_snapshot(&self) -> DarkStatusSnapshot {
        DarkStatusSnapshot {
            cloud_label: self.inner.models.cloud_label.clone(),
            local_label: self.inner.models.local.as_ref().map(|(_, l)| l.clone()),
            local_configured: self.inner.models.local.is_some(),
            busy: self.inner.busy.load(Ordering::SeqCst),
            store_initialized: self.inner.opener.is_initialized(),
            isolated_file_name: self.inner.opener.file_name().to_owned(),
        }
    }

    async fn store(&self) -> Result<&Arc<dyn DarkLineStore>, DarkStoreError> {
        self.inner
            .store
            .get_or_try_init(|| self.inner.opener.open())
            .await
    }

    /// The model, where it runs, whether a reply is being written, and the chat.
    ///
    /// # Errors
    ///
    /// [`DarkStoreError`].
    pub async fn page(&self) -> Result<DarkRoom, DarkStoreError> {
        let models = &self.inner.models;
        let local_label = models.local.as_ref().map(|(_, l)| l.as_str());
        let (model, place) =
            orchestration::format_model_and_place(&models.cloud_label, local_label);
        Ok(DarkRoom {
            model,
            place: Some(place),
            busy: self.inner.busy.load(Ordering::SeqCst),
            chat: self
                .store()
                .await?
                .lines()
                .await?
                .iter()
                .map(|line| {
                    orchestration::format_dark_message(
                        line.id,
                        line.role,
                        line.text.clone(),
                        line.at,
                    )
                })
                .collect(),
        })
    }

    /// Clears the chat.
    ///
    /// # Errors
    ///
    /// [`DarkError::Busy`] while a reply is being written, [`DarkError::Store`].
    pub async fn clear(&self) -> Result<(), DarkError> {
        if self
            .inner
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(DarkError::Busy);
        }
        let cleared = match self.store().await {
            Ok(store) => store.clear().await,
            Err(error) => Err(error),
        };
        self.inner.busy.store(false, Ordering::SeqCst);
        cleared?;
        self.inner.policy.record_clear();
        Ok(())
    }

    /// Stores what the person says and starts the reply on its own task: its events come on
    /// the receiver, the last one `done` or `error`.
    ///
    /// # Errors
    ///
    /// [`DarkError::Blank`], [`DarkError::Busy`], [`DarkError::Store`].
    pub async fn say(&self, text: &str) -> Result<mpsc::UnboundedReceiver<DarkEvent>, DarkError> {
        let Some(text) = orchestration::validate_user_text(text) else {
            return Err(DarkError::Blank);
        };
        if self
            .inner
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(DarkError::Busy);
        }
        let store = match self.store().await {
            Ok(store) => Arc::clone(store),
            Err(error) => {
                self.inner.busy.store(false, Ordering::SeqCst);
                return Err(error.into());
            }
        };
        if let Err(error) = store
            .add(DarkRole::User, text, self.inner.clock.now())
            .await
        {
            self.inner.busy.store(false, Ordering::SeqCst);
            return Err(error.into());
        }
        let (events, receiver) = mpsc::unbounded_channel();
        let service = self.clone();
        self.inner.tracker.spawn(async move {
            let last = match service.reply(store.as_ref(), &events).await {
                Ok(line) => DarkEvent {
                    done: Some(orchestration::format_dark_message(
                        line.id, line.role, line.text, line.at,
                    )),
                    ..DarkEvent::default()
                },
                Err(error) => DarkEvent {
                    error: Some(orchestration::truncate_error(&error)),
                    ..DarkEvent::default()
                },
            };
            service.inner.busy.store(false, Ordering::SeqCst);
            let _unheard = events.send(last);
        });
        Ok(receiver)
    }

    async fn reply(
        &self,
        store: &dyn DarkLineStore,
        events: &mpsc::UnboundedSender<DarkEvent>,
    ) -> Result<DarkLineRecord, String> {
        let history = store.lines().await.map_err(|error| error.to_string())?;
        let lines: Vec<ChatLine> = history
            .iter()
            .map(|line| ChatLine {
                role: match line.role {
                    DarkRole::User => ChatRole::User,
                    DarkRole::Assistant => ChatRole::Assistant,
                },
                content: orchestration::prepare_history_content(line.role, &line.text),
            })
            .collect();
        let emit = |event: DarkEvent| {
            let _unheard = events.send(event);
        };
        let reply = self
            .ask(lines, &emit)
            .await
            .map_err(|error| error.to_string())?;
        store
            .add(DarkRole::Assistant, &reply, self.inner.clock.now())
            .await
            .map_err(|error| error.to_string())
    }

    async fn ask(
        &self,
        lines: Vec<ChatLine>,
        emit: &(dyn Fn(DarkEvent) + Send + Sync),
    ) -> Result<String, ChatModelError> {
        let pieces = |piece: ChatPiece| {
            emit(match piece {
                ChatPiece::Thinking => DarkEvent {
                    thinking: Some(true),
                    ..DarkEvent::default()
                },
                ChatPiece::Text(text) => DarkEvent {
                    delta: Some(text),
                    ..DarkEvent::default()
                },
            });
        };
        let cfg = if self.inner.policy.is_initialized() {
            self.inner.policy.config_snapshot()
        } else {
            orchestration::default_dark_config()
        };
        let models = &self.inner.models;
        let stop = &self.inner.stopping;
        let Some((local, _)) = &models.local else {
            if !cfg.allow_cloud_fallback {
                return Err(ChatModelError::Stream(
                    "Cloud fallback is disabled by Dark Room policy and no local model is configured."
                        .to_owned(),
                ));
            }
            let text = models
                .cloud
                .chat(request(lines, Map::new()), &pieces, stop)
                .await?
                .text;
            self.inner.policy.record_cloud_fallback();
            return Ok(text);
        };
        let mut tried_up = false;
        let mut local_err: Option<ChatModelError> = None;
        if cfg.prefer_local {
            tried_up = local.is_up().await;
            if tried_up {
                let fitted =
                    orchestration::fit_local_history(&lines, |l| l.content.chars().count());
                let wrote = AtomicBool::new(false);
                let local_pieces = |piece: ChatPiece| {
                    if matches!(piece, ChatPiece::Text(_)) {
                        wrote.store(true, Ordering::SeqCst);
                    }
                    pieces(piece);
                };
                let sampling = orchestration::build_local_sampling(&cfg);
                match local
                    .chat(request(fitted, sampling), &local_pieces, stop)
                    .await
                {
                    Ok(ChatReply { text, .. }) => {
                        self.inner.policy.record_local_reply();
                        return Ok(text);
                    }
                    Err(error) if wrote.load(Ordering::SeqCst) => return Err(error),
                    Err(error) => {
                        // Only its kind and status: the error's text may quote the chat.
                        tracing::info!(
                            kind = error.kind(),
                            status = error.status(),
                            "the local model didn't answer; checking fallback policy"
                        );
                        local_err = Some(error);
                    }
                }
            }
        }
        if !cfg.allow_cloud_fallback {
            return Err(local_err.unwrap_or_else(|| {
                ChatModelError::Stream(
                    "Local model is unavailable and cloud fallback is disabled by policy."
                        .to_owned(),
                )
            }));
        }
        let mark = orchestration::fallback_mark(tried_up);
        pieces(ChatPiece::Text(mark.to_owned()));
        let reply = models
            .cloud
            .chat(request(lines, Map::new()), &pieces, stop)
            .await?;
        self.inner.policy.record_cloud_fallback();
        Ok(orchestration::format_fallback_reply(mark, &reply.text))
    }
}

fn request(lines: Vec<ChatLine>, sampling: Map<String, Value>) -> ChatRequest {
    let (max_tokens, sampling) = orchestration::split_max_tokens(sampling);
    ChatRequest {
        model: String::new(),
        system: dark::SYSTEM.to_owned(),
        lines,
        max_tokens,
        sampling,
    }
}
