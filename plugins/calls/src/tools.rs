//! `mac_record` and `call_transcribe`: recording a call on the owner's Mac, and transcribing a
//! recording they share; the transcript comes back as a `call` event.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_core::RoomId;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar,
    RecorderCommand, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::CallsPluginState;
use crate::calls::CallError;

/// Registers `mac_record` and `call_transcribe` in room scope.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &CallsPluginState,
) -> Result<(), PluginError> {
    registrar.register(&[ToolScope::Room], MacRecord(state.clone()))?;
    registrar.register(&[ToolScope::Room], CallTranscribe(state.clone()))?;
    Ok(())
}

/// What `mac_record` does.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum RecordWhat {
    /// Start recording.
    Start,
    /// Stop: the audio goes to the server and is transcribed.
    Stop,
    /// Whether it records, and the last calls.
    Status,
}

/// Records a call on the owner's Mac.
#[derive(Clone, Debug)]
struct MacRecord(CallsPluginState);

/// `mac_record`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct MacRecordArgs {
    /// start, stop or status.
    #[garde(skip)]
    action: RecordWhat,
    /// Who and what the call is ("Weekly with the design team").
    #[garde(length(max = 1000))]
    title: Option<String>,
    /// The task the transcript is for.
    #[garde(skip)]
    task_id: Option<i64>,
    /// A room's name, when the transcript is for another room than this one.
    #[garde(length(max = 200))]
    room: Option<String>,
}

/// The room a tool names (by name or number), else the caller's.
async fn room_of(
    state: &CallsPluginState,
    ctx: &PluginToolContext,
    named: Option<&str>,
) -> Result<RoomId, PluginError> {
    let calls = state
        .calls()
        .ok_or_else(|| PluginError::Internal("calls service not bound".to_owned()))?;
    match named.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => Ok(calls
            .room_named(name)
            .await
            .map_err(|err| PluginError::ToolFailed(err.to_string()))?
            .unwrap_or(ctx.room)),
        None => Ok(ctx.room),
    }
}

/// A call tool's failure: `Calls: <its first line>`.
fn said(error: &CallError) -> PluginToolOutput {
    let text = error.to_string();
    PluginToolOutput::text(format!(
        "Calls: {}",
        text.lines().next().unwrap_or_default()
    ))
}

impl PluginTool for MacRecord {
    type Args = MacRecordArgs;

    fn name(&self) -> &'static str {
        "mac_record"
    }

    fn description(&self) -> &'static str {
        "Record a call on the user's Mac: their microphone and the Mac's sound as two tracks, so \
         the other side of a call (a huddle, Zoom, Meet, FaceTime) is heard even in headphones. \
         When the user says \"record this call\": start (title: who and what; task_id or room: \
         where the transcript goes, default this room). A red dot in the Mac's menu bar shows it. \
         stop when the user says so (or presses Stop): the audio goes to the server and is \
         transcribed there, on the server's own machine; the transcript comes back as a \"call\" \
         event. status: is it recording, and the last calls."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let calls = self
                .0
                .calls()
                .ok_or_else(|| PluginError::Internal("calls service not bound".to_owned()))?;
            let action = match args.action {
                RecordWhat::Status => {
                    return calls
                        .status()
                        .await
                        .map(PluginToolOutput::text)
                        .map_err(|err| PluginError::ToolFailed(err.to_string()));
                }
                RecordWhat::Start => RecorderCommand::Start,
                RecordWhat::Stop => RecorderCommand::Stop,
            };
            let room = room_of(&self.0, ctx, args.room.as_deref()).await?;
            match calls
                .record(action, args.title.as_deref(), args.task_id, room)
                .await
            {
                Ok(text) => Ok(PluginToolOutput::text(
                    text.unwrap_or_else(|| "null".to_owned()),
                )),
                Err(error) => Ok(said(&error)),
            }
        })
    }
}

/// Transcribes a recording the owner shared.
#[derive(Clone, Debug)]
struct CallTranscribe(CallsPluginState);

/// `call_transcribe`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct CallTranscribeArgs {
    /// The file: a chat upload's path, in the server's data folder.
    #[garde(length(min = 1, max = 4096))]
    path: String,
    /// Who and what the call is.
    #[garde(length(max = 1000))]
    title: String,
    /// The task the transcript is for.
    #[garde(skip)]
    task_id: Option<i64>,
    /// A room's name, when the transcript is for another room than this one.
    #[garde(length(max = 200))]
    room: Option<String>,
}

impl PluginTool for CallTranscribe {
    type Args = CallTranscribeArgs;

    fn name(&self) -> &'static str {
        "call_transcribe"
    }

    fn description(&self) -> &'static str {
        "Transcribe a recording of a call that the user shares (a voice memo dropped in the \
         chat: its upload's path) on the server, with its local speech-to-text. path: the file. \
         title: who and what. task_id or room: where the transcript goes (default this room). It \
         runs in the background (a minute or a few for an hour); the transcript comes back as a \
         \"call\" event. One file has no speaker labels: tell who said what from what they say."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let calls = self
                .0
                .calls()
                .ok_or_else(|| PluginError::Internal("calls service not bound".to_owned()))?;
            let room = room_of(&self.0, ctx, args.room.as_deref()).await?;
            match calls
                .transcribe_file(&args.path, &args.title, args.task_id, room)
                .await
            {
                Ok(text) => Ok(PluginToolOutput::text(text)),
                Err(error) => Ok(said(&error)),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use opensecond_core::{ManualClock, OsRandom};

    use super::*;
    use crate::CALLS_MANIFEST;
    use crate::calls::{CallParts, CallService, CallsConfig, NoTranscriber};
    use crate::host::{MemoryCallsStorage, NoCallRecorder};

    #[tokio::test]
    async fn call_tools_register_standalone_schemas_and_run_against_memory_store() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(MemoryCallsStorage::new());
        let calls = CallService::new(CallParts {
            storage,
            recorder: Arc::new(NoCallRecorder),
            transcriber: Arc::new(NoTranscriber),
            clock: Arc::new(ManualClock::new("2026-10-31T10:00:00Z".parse().unwrap())),
            random: Arc::new(OsRandom),
            data_dir: dir.path().to_path_buf(),
            uploads_dir: dir.path().join("uploads"),
            config: CallsConfig::default(),
        });
        let state = CallsPluginState::default();
        state.bind_calls(calls);

        let mut registrar = PluginToolRegistrar::new(&CALLS_MANIFEST);
        register(&mut registrar, &state).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 2);

        let mac_record = tools
            .iter()
            .find(|t| t.tool.name() == "mac_record")
            .unwrap();
        let schema = mac_record.tool.input_schema();
        assert!(
            schema["properties"]["action"]
                .to_string()
                .contains(r##""$ref":"#/$defs/RecordWhat""##),
            "{schema}"
        );
        assert!(schema["$defs"]["RecordWhat"]["enum"].is_array());

        let ctx = PluginToolContext {
            room: RoomId::MAIN,
            worker: None,
            session: None,
            runner: false,
            hut: None,
            inbound_space: None,
            actor_agent_id: None,
        };
        let status = mac_record
            .tool
            .call(&ctx, serde_json::json!({ "action": "status" }))
            .await
            .unwrap();
        assert!(!status.is_error);
        assert!(
            status.content[0]
                .as_text()
                .unwrap()
                .contains("No Mac helper is set up")
        );

        let transcribe = tools
            .iter()
            .find(|t| t.tool.name() == "call_transcribe")
            .unwrap();
        let missing = transcribe
            .tool
            .call(
                &ctx,
                serde_json::json!({ "path": "/nonexistent/file.m4a", "title": "Sync" }),
            )
            .await
            .unwrap();
        assert_eq!(
            missing.content[0].as_text(),
            Some("No audio file at /nonexistent/file.m4a.")
        );
    }
}
