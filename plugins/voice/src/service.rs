//! Voice calls and dictation service logic.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Bytes;
use jiff::tz::TimeZone;
use opensecond_api::voice::{ASK_TOOL, LastCall, NEUTRAL_PERSON_LABEL, PERSON_LABEL, VoiceSession};
use opensecond_core::calls::cut;
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_plugin_sdk::{KernelEventPublisher, PluginContext, timestamp_to_api};
use serde_json::{Value, json};

use crate::host::{
    VoiceAskOutcome, VoiceStorage, VoiceStorageError, VoiceTalkBridge, VoiceTalkError,
    VoiceTelemetryStore,
};
use crate::provider::{RealtimeVoice, SpeechToText, VoiceError};

/// How long `POST /api/voice/ask` waits for the assistant's answer.
const ASK_WAIT: Duration = Duration::from_secs(120);
/// How often it looks for the answer.
const ASK_POLL: Duration = Duration::from_millis(700);

/// Why a voice request failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VoiceFailure {
    /// The provider failed (502, with its words).
    #[error(transparent)]
    Provider(#[from] VoiceError),
    /// The request could not be said in the chat.
    #[error(transparent)]
    Talk(#[from] VoiceTalkError),
    /// Persistence failed.
    #[error("storage error: {0}")]
    Storage(#[from] VoiceStorageError),
}

/// How the voice service is configured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceConfig {
    /// The labels a call's transcript gives the person's lines (`Me:`): a transcript with a
    /// line starting with one of them is followed up. Empty labels are ignored.
    pub person_labels: Vec<String>,
}

impl Default for VoiceConfig {
    /// The app's label ([`PERSON_LABEL`]) and the neutral one
    /// ([`NEUTRAL_PERSON_LABEL`]).
    fn default() -> Self {
        Self {
            person_labels: vec![PERSON_LABEL.to_owned(), NEUTRAL_PERSON_LABEL.to_owned()],
        }
    }
}

/// What the voice service is built from.
#[derive(Debug)]
pub struct VoiceParts {
    /// Dictation's speech to text.
    pub speech: Arc<dyn SpeechToText>,
    /// The calls' realtime voice.
    pub realtime: Arc<dyn RealtimeVoice>,
    /// Domain-neutral persistence backend.
    pub storage: Arc<dyn VoiceStorage>,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The server's time zone, for the call's local time.
    pub zone: TimeZone,
    /// The labels of the person's lines.
    pub config: VoiceConfig,
}

#[derive(Debug)]
struct Telemetry {
    store: VoiceTelemetryStore,
    events: Option<KernelEventPublisher>,
}

/// Voice calls and dictation.
#[derive(Clone, Debug)]
pub struct VoiceService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    speech: Arc<dyn SpeechToText>,
    realtime: Arc<dyn RealtimeVoice>,
    storage: Arc<dyn VoiceStorage>,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    /// The labels of the person's lines, none empty.
    person_labels: Vec<String>,
    ctx: OnceLock<PluginContext>,
    telemetry: OnceLock<Telemetry>,
    seq: AtomicU64,
}

impl VoiceService {
    /// Creates a voice service from its injected parts.
    #[must_use]
    pub fn new(parts: VoiceParts) -> Self {
        let VoiceParts {
            speech,
            realtime,
            storage,
            clock,
            zone,
            config,
        } = parts;
        let person_labels = config
            .person_labels
            .into_iter()
            .filter(|label| !label.is_empty())
            .collect();
        Self {
            inner: Arc::new(Inner {
                speech,
                realtime,
                storage,
                clock,
                zone,
                person_labels,
                ctx: OnceLock::new(),
                telemetry: OnceLock::new(),
                seq: AtomicU64::new(1),
            }),
        }
    }

    pub(crate) fn attach_context(&self, ctx: PluginContext) {
        drop(self.inner.ctx.set(ctx));
    }

    pub(crate) fn attach_telemetry(
        &self,
        store: VoiceTelemetryStore,
        events: Option<KernelEventPublisher>,
    ) {
        drop(self.inner.telemetry.set(Telemetry { store, events }));
    }

    async fn emit_telemetry(
        &self,
        kind: &str,
        room_id: Option<i64>,
        seconds: Option<f64>,
        summary: Option<String>,
        payload: Value,
    ) {
        let Some(telemetry) = self.inner.telemetry.get() else {
            return;
        };
        let now = self.inner.clock.now();
        let seq = self.inner.seq.fetch_add(1, Ordering::Relaxed);
        let id = format!("{kind}-{}-{seq}", now.as_second());
        if let Err(err) = telemetry
            .store
            .record(id, kind, room_id, seconds, summary, now.as_second())
            .await
        {
            tracing::debug!(%err, kind, "voice telemetry write skipped");
        }
        if let Some(publisher) = &telemetry.events
            && let Err(err) = publisher.publish(kind, payload)
        {
            tracing::debug!(%err, kind, "voice telemetry event skipped");
        }
    }

    /// Whether dictation (and calls) work: the server has a speech provider.
    pub async fn ready(&self) -> bool {
        self.inner.speech.ready().await
    }

    /// The phone's report of the last call.
    ///
    /// # Errors
    ///
    /// [`VoiceStorageError`].
    pub async fn last_call(&self) -> Result<Option<LastCall>, VoiceStorageError> {
        self.inner.storage.get_last_call().await
    }

    /// What the voice model is told before the person says a word; `name`: the custom assistant
    /// name configured by the owner, if any.
    fn instructions(&self, name: Option<&str>) -> String {
        let now = self.inner.zone.to_datetime(self.inner.clock.now());
        let local = now.strftime("%A %H:%M");
        let named = name.map_or_else(String::new, |name| {
            format!(
                " The owner named you {name}: that is your name. Call yourself {name}, and answer to it."
            )
        });
        format!(
            "You are the user's personal assistant, on a voice call with them (they may be \
             driving: keep it short, clear, hands-free).{named} Speak like a warm, trusted assistant: \
             natural, brief sentences, no lists or markdown read out, no machine details. Answer \
             in the language they speak. Local time: {local}.\n\n\
             You are the assistant's voice. The real assistant (the one with their messages, \
             calendar, work, health, memory and the power to act) answers through the \
             {ASK_TOOL} tool: use it for anything about their messages, people, work or \
             calendar, and anything they want done, remembered or changed. Before calling it, \
             say a few words (\"Let me check.\" / \"On it.\"), then read its answer back \
             naturally and briefly. If it says it started a background job, tell them you'll \
             let them know when it's done."
        )
    }

    /// A key for one call.
    ///
    /// # Errors
    ///
    /// [`VoiceFailure::Provider`] when the provider isn't set up or refuses, or
    /// [`VoiceFailure::Storage`] if reading the assistant name fails.
    pub async fn session(&self) -> Result<VoiceSession, VoiceFailure> {
        tracing::info!("a voice call is starting");
        let name = self.inner.storage.assistant_name().await?;
        let key = self
            .inner
            .realtime
            .session(self.instructions(name.as_deref()))
            .await?;
        self.emit_telemetry(
            "voice_session_started",
            None,
            None,
            Some(key.model.clone()),
            json!({ "model": key.model }),
        )
        .await;
        Ok(VoiceSession {
            ok: true,
            key: key.key,
            expires_at: key.expires_at,
            model: key.model,
        })
    }

    /// The call asks the assistant: `request` goes into `room`'s chat (through `talk`) as the
    /// person's words (marked as voice), and the assistant's first answer after it comes back
    /// (two minutes at most; after that, a line saying the answer will be in the chat).
    ///
    /// # Errors
    ///
    /// [`VoiceFailure::Talk`] when it can't be said, or [`VoiceFailure::Storage`] when polling
    /// for the reply fails.
    pub async fn ask(
        &self,
        talk: &dyn VoiceTalkBridge,
        request: &str,
        room: RoomId,
    ) -> Result<String, VoiceFailure> {
        let said_id = match talk
            .say_voice(room, format!("(by voice) {request}"))
            .await?
        {
            VoiceAskOutcome::Queued => {
                return Ok(
                    "It's queued behind what the assistant is doing now; the answer will be in the chat."
                        .to_owned(),
                );
            }
            VoiceAskOutcome::Message { draining: true, .. } => {
                return Ok(
                    "The server is restarting; the answer will be in the chat right after."
                        .to_owned(),
                );
            }
            VoiceAskOutcome::Message {
                id,
                draining: false,
            } => id,
        };
        let deadline = tokio::time::Instant::now() + ASK_WAIT;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(ASK_POLL).await;
            if let Some(answer) = self.assistant_reply_after(room, said_id).await? {
                return Ok(answer);
            }
        }
        Ok("The assistant is still working on it; the answer will be in the chat.".to_owned())
    }

    async fn assistant_reply_after(
        &self,
        room: RoomId,
        after: MessageId,
    ) -> Result<Option<String>, VoiceStorageError> {
        if let Some(ctx) = self.inner.ctx.get()
            && let Ok(reader) = ctx.turn_reader()
        {
            let messages = reader
                .messages_after(room, after)
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))?;
            return Ok(messages
                .into_iter()
                .find(|message| message.author == "assistant" && !message.text.is_empty())
                .map(|message| message.text));
        }
        self.inner.storage.assistant_reply_after(room, after).await
    }

    /// The call ended: the phone's report is kept (and logged), and what was said goes to
    /// `room`'s assistant when the person said anything.
    ///
    /// # Errors
    ///
    /// [`VoiceStorageError`].
    pub async fn done(
        &self,
        seconds: f64,
        diag: Option<&str>,
        transcript: &str,
        room: RoomId,
    ) -> Result<(), VoiceStorageError> {
        let now = self.inner.clock.now();
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };
        let report = format!(
            "{} call ended ({:.0} s): {}",
            timestamp_to_api(now).as_str(),
            (seconds + 0.5).floor(),
            cut(diag.unwrap_or("no report"), 400)
        );
        tracing::info!(%report, "the phone's report of a voice call");
        self.inner
            .storage
            .set_last_call(&LastCall {
                report: report.clone(),
                transcript: cut(transcript, 2000),
            })
            .await?;
        let followed_up = said_by_the_person(transcript, &self.inner.person_labels);
        if followed_up {
            let minutes = ((seconds / 60.0 + 0.5).floor()).max(1.0);
            let text = format!(
                "Voice call with the user ({minutes:.0} min). What was said:\n{}\nFollow up on \
                 anything they asked for that {ASK_TOOL} didn't already handle; otherwise \
                 NO_REPLY.",
                cut(transcript, 6000)
            );
            self.inner.storage.add_voice_event(room, text, now).await?;
        }
        self.emit_telemetry(
            "voice_call_completed",
            Some(room.get()),
            Some(seconds),
            Some(report),
            json!({
                "room": room.get(),
                "seconds": seconds,
                "followedUp": followed_up,
            }),
        )
        .await;
        Ok(())
    }

    /// Dictation: what `audio` (a file called `name`) says; `words` are names it may have.
    ///
    /// # Errors
    ///
    /// [`VoiceFailure::Provider`].
    pub async fn transcribe(
        &self,
        audio: Bytes,
        name: &str,
        words: &str,
    ) -> Result<String, VoiceFailure> {
        let prompt = if words.is_empty() {
            String::new()
        } else {
            format!("Names that may come up: {words}.")
        };
        let audio_bytes = audio.len();
        let text = self
            .inner
            .speech
            .transcribe(audio, name.to_owned(), prompt)
            .await?;
        self.emit_telemetry(
            "voice_transcribed",
            None,
            None,
            Some(format!("{name} ({audio_bytes} bytes)")),
            json!({ "name": name, "bytes": audio_bytes }),
        )
        .await;
        Ok(text)
    }
}

/// Whether `transcript` has a line of the person's: one starting with one of `labels`.
fn said_by_the_person(transcript: &str, labels: &[String]) -> bool {
    transcript
        .lines()
        .any(|line| labels.iter().any(|label| line.starts_with(label.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_under_any_person_label_is_the_person_s() {
        let labels = VoiceConfig::default().person_labels;
        assert!(said_by_the_person(
            &format!("{PERSON_LABEL} what's next?\nAssistant: Lunch."),
            &labels
        ));
        assert!(said_by_the_person(
            "Assistant: Hello.\nMe: call my sister",
            &labels
        ));
        assert!(!said_by_the_person(
            "Assistant: Hello?\n  Me: indented",
            &labels
        ));
        assert!(!said_by_the_person("Assistant: Hello? Me: no", &labels));
        assert!(!said_by_the_person("", &labels));
        let own = ["You:".to_owned()];
        assert!(said_by_the_person("You: hi", &own));
        assert!(!said_by_the_person("Me: hi", &own));
    }
}
