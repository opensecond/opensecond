//! The owner's messages from outside the app, and the assistant's own WhatsApp number: Slack
//! ([`crate::slack`]), Gmail read only ([`crate::gmail`]), voice notes as text
//! ([`crate::voice_notes`]), the Mac's iMessage, SMS and WhatsApp through the Mac helper
//! ([`crate::messages`]), the assistant's own WhatsApp number ([`crate::whatsapp`]), and sending
//! as the owner on Slack and through WhatsApp Web, each only after the owner's OK on the exact text
//! ([`crate::guard`]).
//!
//! Every outside service is a trait with a real implementation, configured from the server's
//! configuration, and a stand-in for when it isn't set up ([`MessagingDeps`]); the tokens are
//! files in the secrets directory, read at every use. What messaging needs from the tasks and
//! the guard rails is behind [`crate::hooks`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use opensecond_core::{Clock, RandomSource};
use tokio_util::sync::CancellationToken;

use crate::context::{Context, ContextParts};
use crate::gmail::{GmailParts, GmailService, GoogleApi, NoGoogleApi};
use crate::hooks::{CardOnly, SendOks, Tasks};
use crate::host::{
    IntakeRoutingStorage, MailStorage, MessagingCoreStorage, MessagingRoomStore, SignalDispatcher,
    SlackStorage, VoiceNoteStorage, WhatsAppStorage,
};
use crate::mac::{MacMessages, NoMacMessages};
use crate::messages::Messages;
use crate::news::{News, NewsParts};
use crate::router::IntakeRouter;
use crate::secrets::Secrets;
use crate::slack::{NoSlackApi, SlackApi, SlackParts, SlackService};
use crate::voice_notes::{NoTranscriber, Transcriber, VoiceNotes, VoiceParts};
use crate::whatsapp::{NoWaDaemon, WaDaemon, WhatsAppOptions, WhatsAppParts, WhatsAppService};
use crate::whatsapp_web::{NoWhatsAppWeb, WhatsAppSend, WhatsAppWeb};
use crate::{context, gmail, slack};

/// How often new messages are collected.
const COLLECT_EVERY: Duration = Duration::from_secs(120);
/// How often voice notes due a try are started.
const VOICE_EVERY: Duration = Duration::from_secs(60);

/// The outside services messaging reaches, and how it is set up: what a test swaps.
#[derive(Clone, Debug)]
pub struct MessagingDeps {
    /// Slack's Web API.
    pub slack: Arc<dyn SlackApi>,
    /// Gmail's API.
    pub google: Arc<dyn GoogleApi>,
    /// Speech to text.
    pub transcriber: Arc<dyn Transcriber>,
    /// The Mac helper's message routes.
    pub mac: Arc<dyn MacMessages>,
    /// The WhatsApp daemon of the assistant's own number.
    pub wa_daemon: Arc<dyn WaDaemon>,
    /// WhatsApp Web in the server's browser.
    pub wa_web: Arc<dyn WhatsAppWeb>,
    /// The tasks; none: the server's own ([`MessagingParts::tasks`]).
    pub tasks: Option<Arc<dyn Tasks>>,
    /// The other ways the owner OKs a message.
    pub oks: Arc<dyn SendOks>,
    /// Where Google sends the owner back when the server's own Google client signs an account
    /// in; none: `<public url>/gmail/callback`. The connections' auth broker uses it.
    pub gmail_callback: Option<String>,
    /// The name a WhatsApp group message starts with to address the assistant.
    pub wake_name: String,
    /// The owner's own phone number, to name the owner in WhatsApp chats.
    pub owner_phone: Option<String>,
    /// The owner's name, as a group chat mentions them: such a mention wakes the assistant at
    /// once ([`crate::news`]); none: no group mention does.
    pub owner_name: Option<String>,
    /// The assistant's WhatsApp number, to link.
    pub assistant_phone: Option<String>,
    /// The longest voice note transcribed, in seconds.
    pub voice_max_seconds: f64,
    /// The pause before a voice note is tried again at once.
    pub voice_retry_pause: Duration,
    /// The first pause before Slack's live socket is opened again after a failure.
    pub slack_live_pause: Duration,
}

impl Default for MessagingDeps {
    /// Nothing set up: every outside service stands in, the server's own tasks, only the
    /// card's OK.
    fn default() -> Self {
        Self {
            slack: Arc::new(NoSlackApi),
            google: Arc::new(NoGoogleApi),
            transcriber: Arc::new(NoTranscriber),
            mac: Arc::new(NoMacMessages),
            wa_daemon: Arc::new(NoWaDaemon),
            wa_web: Arc::new(NoWhatsAppWeb),
            tasks: None,
            oks: Arc::new(CardOnly),
            gmail_callback: None,
            wake_name: "opensecond".to_owned(),
            owner_phone: None,
            owner_name: None,
            assistant_phone: None,
            voice_max_seconds: opensecond_core::messaging::voice::MAX_SECONDS,
            voice_retry_pause: Duration::from_secs(3),
            slack_live_pause: Duration::from_secs(3),
        }
    }
}

/// What the messaging services are built from besides their dependencies.
#[derive(Clone, Debug)]
pub struct MessagingParts {
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// Where one-time links get their randomness.
    pub random: Arc<dyn RandomSource>,
    /// Core settings, log, events, chat, agent-room check, push, and person-card storage port.
    pub core: Arc<dyn MessagingCoreStorage>,
    /// Slack message persistence port.
    pub slack_store: Arc<dyn SlackStorage>,
    /// Mail message persistence port.
    pub mail_store: Arc<dyn MailStorage>,
    /// Voice note persistence port.
    pub voice_store: Arc<dyn VoiceNoteStorage>,
    /// WhatsApp persistence port.
    pub whatsapp_store: Arc<dyn WhatsAppStorage>,
    /// Room lookup/creation port for WhatsApp.
    pub rooms: Arc<dyn MessagingRoomStore>,
    /// Routing snapshot loader port for `IntakeRouter`.
    pub routing: Arc<dyn IntakeRoutingStorage>,
    /// Folder where `slack_file` saves downloaded files.
    pub files_dir: PathBuf,
    /// The secrets directory.
    pub secrets_dir: PathBuf,
    /// Where the owner's devices reach this server.
    pub public_url: String,
    /// The server's tasks, unless [`MessagingDeps::tasks`] names others.
    pub tasks: Arc<dyn Tasks>,
    /// Sign-in is only reported: a message sent as the owner goes out on its own card's answer
    /// or the standing list only ([`ContextParts::card_oks_only`]).
    pub card_oks_only: bool,
    /// The Gmail accounts signed in, their tokens and cursors (the connections service).
    pub mail_auth: Arc<dyn gmail::MailAuth>,
    /// What posts `slack_send`'s messages (the connections service, on the connector library).
    pub slack_poster: Arc<dyn slack::SlackPoster>,
}

/// Every messaging service, wired once. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Messaging {
    ctx: Context,
    slack: SlackService,
    gmail: GmailService,
    voice: VoiceNotes,
    whatsapp: WhatsAppService,
    whatsapp_send: WhatsAppSend,
    messages: Messages,
    news: News,
}

impl Messaging {
    /// The services wired from `deps` and `parts`.
    #[must_use]
    pub fn new(deps: MessagingDeps, parts: MessagingParts) -> Self {
        let secrets = Secrets::new(parts.secrets_dir);
        let ctx = Context::new(ContextParts {
            clock: Arc::clone(&parts.clock),
            random: parts.random,
            core: parts.core,
            tasks: deps.tasks.unwrap_or(parts.tasks),
            oks: deps.oks,
            secrets,
            card_oks_only: parts.card_oks_only,
        });
        let voice = VoiceNotes::new(
            ctx.clone(),
            VoiceParts {
                store: parts.voice_store,
                slack_store: Arc::clone(&parts.slack_store),
                slack: Arc::clone(&deps.slack),
                mac: Arc::clone(&deps.mac),
                transcriber: deps.transcriber,
                max_seconds: deps.voice_max_seconds,
                retry_pause: deps.voice_retry_pause,
            },
        );
        let slack = SlackService::new(
            ctx.clone(),
            SlackParts {
                store: parts.slack_store,
                api: deps.slack,
                mac: Arc::clone(&deps.mac),
                voice: voice.clone(),
                files: parts.files_dir,
                live_pause: deps.slack_live_pause,
                poster: parts.slack_poster,
            },
        );
        let public = parts.public_url.trim_end_matches('/').to_owned();
        let gmail = GmailService::new(
            ctx.clone(),
            GmailParts {
                store: parts.mail_store,
                api: deps.google,
                auth: parts.mail_auth,
            },
        );
        let whatsapp = WhatsAppService::new(
            ctx.clone(),
            WhatsAppParts {
                store: parts.whatsapp_store,
                rooms: parts.rooms,
                daemon: deps.wa_daemon,
                options: WhatsAppOptions {
                    name: deps.wake_name,
                    owner_phone: deps.owner_phone,
                    phone: deps.assistant_phone,
                    public_url: public,
                },
            },
        );
        let whatsapp_send = WhatsAppSend::new(ctx.clone(), Arc::clone(&deps.mac), deps.wa_web);
        let router = IntakeRouter::new(parts.routing);
        let news = News::new(NewsParts {
            ctx: ctx.clone(),
            mac: Arc::clone(&deps.mac),
            slack: slack.clone(),
            gmail: gmail.clone(),
            voice: voice.clone(),
            owner: deps.owner_name,
            router,
        });
        let messages = Messages::new(
            deps.mac,
            slack.clone(),
            gmail.clone(),
            voice.clone(),
            parts.clock,
        );
        Self {
            ctx,
            slack,
            gmail,
            voice,
            whatsapp,
            whatsapp_send,
            messages,
            news,
        }
    }

    /// Binds a [`SignalDispatcher`] so ingested signals dispatch `on_signal_event`.
    pub fn use_hooks(&self, dispatcher: Arc<dyn SignalDispatcher>) {
        self.ctx.use_hooks(dispatcher);
    }

    /// Where each message sent as the owner leaves its ledger row.
    pub fn use_ledger(&self, ledger: Arc<dyn context::SendLedger>) {
        self.ctx.use_ledger(ledger);
    }

    /// The owner's Slack.
    #[must_use]
    pub fn slack(&self) -> &SlackService {
        &self.slack
    }

    /// The owner's Gmail accounts.
    #[must_use]
    pub fn gmail(&self) -> &GmailService {
        &self.gmail
    }

    /// Voice notes.
    #[must_use]
    pub fn voice(&self) -> &VoiceNotes {
        &self.voice
    }

    /// The assistant's own WhatsApp number.
    #[must_use]
    pub fn whatsapp(&self) -> &WhatsAppService {
        &self.whatsapp
    }

    /// Sending as the owner through WhatsApp Web.
    #[must_use]
    pub fn whatsapp_send(&self) -> &WhatsAppSend {
        &self.whatsapp_send
    }

    /// The owner's messages, read together.
    #[must_use]
    pub fn messages(&self) -> &Messages {
        &self.messages
    }

    /// The look for news in the owner's chats.
    #[must_use]
    pub fn news(&self) -> &News {
        &self.news
    }

    /// One round of collecting: Slack's workspaces connected and the owner's own messages
    /// read, Slack's notifications and the Slack app's saved messages from the Mac, and new
    /// mail. Each source's failure is logged, never thrown.
    pub async fn collect(&self) {
        self.slack.connect_all().await;
        self.slack.collect_mine().await;
        if let Err(error) = self.slack.collect_notifications().await {
            tracing::debug!(error, "Slack's notifications weren't read from the Mac");
        }
        if let Err(error) = self.slack.collect_own().await {
            tracing::debug!(
                error,
                "the owner's Slack messages weren't read from the Mac"
            );
        }
        self.gmail.collect().await;
    }

    /// Collects every 2 minutes, each round followed by the look for news ([`News::tick`]),
    /// and starts the voice notes due a try every minute, until `stop`.
    pub async fn keep_collecting(self, stop: CancellationToken) {
        let mut collect = tokio::time::interval(COLLECT_EVERY);
        let mut voice = tokio::time::interval(VOICE_EVERY);
        collect.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        voice.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => {
                    self.slack.stop_live();
                    return;
                }
                _ = collect.tick() => {
                    self.collect().await;
                    self.news.tick().await;
                }
                _ = voice.tick() => {
                    if let Err(error) = self.voice.tick().await {
                        tracing::warn!(%error, "voice notes due weren't started");
                    }
                }
            }
        }
    }
}
