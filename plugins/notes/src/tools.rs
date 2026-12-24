//! `notes`, `note_search`, and `diary_write` MCP tools contributed by `opensecond-plugin-notes`.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_core::memory::notes::render_days;
use opensecond_core::memory::recall::{LIMITS, render};
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::NotesPluginState;
use crate::service::NoteError;

const NOTE_SCOPES: &[ToolScope] = &[ToolScope::Room];

/// What every notes tool says about them.
macro_rules! private {
    () => {
        " Theirs alone: never quote or pass them to anyone else (another person's chat, a \
         worker's brief, another person's room) unless they ask."
    };
}

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    state: &NotesPluginState,
) -> Result<(), PluginError> {
    registry.register(NOTE_SCOPES, NotesTool(state.clone()))?;
    registry.register(NOTE_SCOPES, NoteSearchTool(state.clone()))?;
    registry.register(NOTE_SCOPES, DiaryWriteTool(state.clone()))?;
    Ok(())
}

/// The owner's quick notes, day by day.
#[derive(Clone, Debug)]
struct NotesTool(NotesPluginState);

/// `notes`' arguments.
#[derive(Clone, Debug, Default, Deserialize, ToSchema, Validate)]
struct NotesArgs {
    /// One day (YYYY-MM-DD); default today.
    #[garde(length(max = 10))]
    day: Option<String>,
    /// The first day of a range.
    #[garde(length(max = 10))]
    from: Option<String>,
    /// The last day of a range.
    #[garde(length(max = 10))]
    to: Option<String>,
}

impl PluginTool for NotesTool {
    type Args = NotesArgs;

    fn name(&self) -> &'static str {
        "notes"
    }

    fn description(&self) -> &'static str {
        concat!(
            "The user's quick notes, their diary: what they wrote during the day (a thought, \
             what happened, an idea, how they feel, a to-do), with times, day by day, and your \
             own entry for each day. day: one day (YYYY-MM-DD, default today); or from/to for \
             a range.",
            private!()
        )
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("notes service not bound".to_owned()))?;
            let list = if args.from.is_some() || args.to.is_some() {
                service.list(args.from.as_deref(), args.to.as_deref()).await
            } else {
                let day = args.day.unwrap_or_else(|| service.today());
                service.list(Some(&day), Some(&day)).await
            }
            .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text(render_days(&list, service.zone())))
        })
    }
}

/// The default number of hits.
const fn eight() -> usize {
    LIMITS.0
}

/// Searches the owner's quick notes.
#[derive(Clone, Debug)]
struct NoteSearchTool(NotesPluginState);

/// `note_search`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct NoteSearchArgs {
    /// What to look for.
    #[garde(length(chars, min = 2, max = 2000))]
    q: String,
    /// How many hits, 1 to 30 (default 8).
    #[serde(default = "eight")]
    #[garde(range(min = 1, max = 30))]
    limit: usize,
}

impl PluginTool for NoteSearchTool {
    type Args = NoteSearchArgs;

    fn name(&self) -> &'static str {
        "note_search"
    }

    fn description(&self) -> &'static str {
        concat!(
            "Search the user's quick notes (their diary) by meaning and by words, e.g. \"what \
             did they say about sleep\".",
            private!()
        )
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let recall = self
                .0
                .recall()
                .ok_or_else(|| PluginError::Internal("note recall bridge not bound".to_owned()))?;
            let found = recall
                .search_notes(&args.q, args.limit)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            Ok(PluginToolOutput::text(render(&found)))
        })
    }
}

/// Writes the assistant's entry in the diary.
#[derive(Clone, Debug)]
struct DiaryWriteTool(NotesPluginState);

/// `diary_write`'s arguments.
#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct DiaryWriteArgs {
    /// The entry: a plain, warm few lines.
    #[garde(length(chars, min = 10, max = 2000))]
    text: String,
    /// The day (YYYY-MM-DD, today or before); default today.
    #[garde(length(max = 32))]
    day: Option<String>,
}

impl PluginTool for DiaryWriteTool {
    type Args = DiaryWriteArgs;

    fn name(&self) -> &'static str {
        "diary_write"
    }

    fn description(&self) -> &'static str {
        "Write your own entry in the user's diary for a day (default today): a plain, warm few \
         lines on what the day was (what moved, what they did, what's left), in your voice, \
         shown as yours under their notes. One per day: writing again replaces it. The evening \
         wrap writes it."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("notes service not bound".to_owned()))?;
            match service.write(&args.text, args.day.as_deref()).await {
                Ok(note) => Ok(PluginToolOutput::text(format!(
                    "Written in the user's diary for {}.",
                    note.day
                ))),
                Err(NoteError::Refused(refusal)) => {
                    Ok(PluginToolOutput::error(refusal.to_string()))
                }
                Err(error) => Err(PluginError::ToolFailed(error.to_string())),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jiff::tz::TimeZone;
    use opensecond_core::{ManualClock, RoomId};

    use super::*;
    use crate::NOTES_MANIFEST;
    use crate::service::NoteService;
    use crate::storage::{MemoryNoteStorage, NoNoteRecall};

    #[tokio::test]
    async fn diary_and_notes_and_search_tools_work_end_to_end() {
        let state = NotesPluginState::default();
        let mem = Arc::new(MemoryNoteStorage::new());
        let clock = Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap()));
        let svc = NoteService::new(mem, clock, TimeZone::UTC);
        state.bind_service(svc.clone());
        state.bind_recall(Arc::new(NoNoteRecall));

        let mut registrar = PluginToolRegistrar::new(&NOTES_MANIFEST);
        register(&mut registrar, &state).unwrap();
        assert_eq!(registrar.into_tools().len(), 3);

        let ctx = PluginToolContext {
            room: RoomId::MAIN,
            worker: None,
            session: None,
            runner: false,
            hut: None,
            inbound_space: None,
            actor_agent_id: None,
        };

        svc.save("note-0001", "Insomnia again", None).await.unwrap();
        let wrote = DiaryWriteTool(state.clone())
            .call(
                &ctx,
                DiaryWriteArgs {
                    text: "A slow, quiet day.".to_owned(),
                    day: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            wrote.content[0].as_text(),
            Some("Written in the user's diary for 2026-10-21.")
        );

        let future = DiaryWriteTool(state.clone())
            .call(
                &ctx,
                DiaryWriteArgs {
                    text: "Not yet written.".to_owned(),
                    day: Some("2999-01-01".to_owned()),
                },
            )
            .await
            .unwrap();
        assert!(future.is_error);

        let listed = NotesTool(state.clone())
            .call(&ctx, NotesArgs::default())
            .await
            .unwrap();
        let body = listed.content[0].as_text().unwrap();
        assert!(body.contains("Insomnia again"));
        assert!(body.contains("A slow, quiet day."));

        let searched = NoteSearchTool(state)
            .call(
                &ctx,
                NoteSearchArgs {
                    q: "insomnia".to_owned(),
                    limit: 5,
                },
            )
            .await
            .unwrap();
        assert!(searched.content[0].as_text().is_some());
    }
}
