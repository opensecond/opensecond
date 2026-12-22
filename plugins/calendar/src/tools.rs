//! `calendar`, `reminders`, `add_event` and `add_reminder` MCP tools contributed by
//! `opensecond-plugin-calendar`.

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::CalendarPluginState;
use crate::storage::CloudNewEvent;

const CALENDAR_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker, ToolScope::Family];
const REMINDERS_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];
const MUTATION_SCOPES: &[ToolScope] = &[ToolScope::Room];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    state: &CalendarPluginState,
) -> Result<(), PluginError> {
    registry.register(CALENDAR_SCOPES, CalendarTool(state.clone()))?;
    registry.register(REMINDERS_SCOPES, RemindersTool(state.clone()))?;
    registry.register(MUTATION_SCOPES, AddReminderTool(state.clone()))?;
    registry.register(MUTATION_SCOPES, AddEventTool(state.clone()))?;
    Ok(())
}

/// Builds a JSON object from optional string pairs, skipping absent values.
fn pick(pairs: &[(&str, Option<&str>)]) -> Map<String, Value> {
    let mut map = Map::new();
    for (key, value) in pairs {
        if let Some(text) = value {
            map.insert((*key).to_owned(), Value::String((*text).to_owned()));
        }
    }
    map
}

fn week() -> u32 {
    7
}

#[derive(Clone, Debug)]
struct CalendarTool(CalendarPluginState);

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct CalendarArgs {
    /// How many days, from today.
    #[serde(default = "week")]
    #[garde(range(min = 1, max = 60))]
    #[schema(minimum = 1, maximum = 60, default = 7)]
    days: u32,
}

impl PluginTool for CalendarTool {
    type Args = CalendarArgs;

    fn name(&self) -> &'static str {
        "calendar"
    }

    fn description(&self) -> &'static str {
        "The user's calendar events from today on (all their accounts): title, start, end (UTC \
         ISO: say them in the user's local time), calendar, location, number of people."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            if let Some(cloud) = self.0.cloud()
                && let Some(result) = cloud.upcoming(ctx.room, ctx.worker, args.days).await
            {
                return Ok(match result {
                    Ok(events) => PluginToolOutput::text(events),
                    Err(why) => PluginToolOutput::error(why),
                });
            }
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("calendar service not bound".to_owned()))?;
            service
                .upcoming(args.days)
                .await
                .map(PluginToolOutput::text)
                .map_err(|err| PluginError::ToolFailed(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct RemindersTool(CalendarPluginState);

impl PluginTool for RemindersTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "reminders"
    }

    fn description(&self) -> &'static str {
        "The user's open reminders (their Reminders app, all lists), with due dates."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        _args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("calendar service not bound".to_owned()))?;
            service
                .reminders()
                .await
                .map(PluginToolOutput::text)
                .map_err(|err| PluginError::ToolFailed(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct AddReminderTool(CalendarPluginState);

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct AddReminderArgs {
    /// What to be reminded of.
    #[garde(length(min = 1, max = 1000))]
    title: String,
    /// ISO date-time with offset, e.g. 2026-10-13T17:00:00+03:00.
    #[garde(length(max = 64))]
    due: Option<String>,
    /// The list it goes in.
    #[garde(length(max = 200))]
    list: Option<String>,
    /// Notes.
    #[garde(length(max = 10_000))]
    notes: Option<String>,
}

impl PluginTool for AddReminderTool {
    type Args = AddReminderArgs;

    fn name(&self) -> &'static str {
        "add_reminder"
    }

    fn description(&self) -> &'static str {
        "Add a reminder to the user's Reminders app (syncs to all their devices and alerts them \
         at `due`). For \"remind me...\" requests."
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
                .ok_or_else(|| PluginError::Internal("calendar service not bound".to_owned()))?;
            let reminder = pick(&[
                ("title", Some(args.title.as_str())),
                ("due", args.due.as_deref()),
                ("list", args.list.as_deref()),
                ("notes", args.notes.as_deref()),
            ]);
            service
                .add_reminder(reminder)
                .await
                .map(PluginToolOutput::text)
                .map_err(|err| PluginError::ToolFailed(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct AddEventTool(CalendarPluginState);

#[derive(Clone, Debug, Deserialize, ToSchema, Validate)]
struct AddEventArgs {
    /// The event's title.
    #[garde(length(min = 1, max = 1000))]
    title: String,
    /// When it starts: ISO date-time with offset.
    #[garde(length(min = 1, max = 64))]
    start: String,
    /// When it ends: ISO date-time with offset.
    #[garde(length(min = 1, max = 64))]
    end: String,
    /// The calendar it goes in.
    #[garde(length(max = 200))]
    calendar: Option<String>,
    /// Where.
    #[garde(length(max = 1000))]
    location: Option<String>,
    /// Notes.
    #[garde(length(max = 10_000))]
    notes: Option<String>,
}

impl PluginTool for AddEventTool {
    type Args = AddEventArgs;

    fn name(&self) -> &'static str {
        "add_event"
    }

    fn description(&self) -> &'static str {
        "Add an event to the user's calendar, only them (no invitees, ever). For blocking time \
         or noting something they asked for; it shows as focus time in their calendar."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            if let Some(cloud) = self.0.cloud()
                && let Some(result) = cloud
                    .add_event(
                        ctx.room,
                        ctx.worker,
                        CloudNewEvent {
                            title: args.title.clone(),
                            start: args.start.clone(),
                            end: args.end.clone(),
                            location: args.location.clone(),
                            notes: args.notes.clone(),
                        },
                    )
                    .await
            {
                return Ok(match result {
                    Ok(said) => PluginToolOutput::text(said),
                    Err(why) => PluginToolOutput::error(why),
                });
            }
            let service = self
                .0
                .service()
                .ok_or_else(|| PluginError::Internal("calendar service not bound".to_owned()))?;
            let event = pick(&[
                ("title", Some(args.title.as_str())),
                ("start", Some(args.start.as_str())),
                ("end", Some(args.end.as_str())),
                ("calendar", args.calendar.as_deref()),
                ("location", args.location.as_deref()),
                ("notes", args.notes.as_deref()),
            ]);
            service
                .add_event(event)
                .await
                .map(PluginToolOutput::text)
                .map_err(|err| PluginError::ToolFailed(err.to_string()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_given_fields_are_picked() {
        let picked = pick(&[("title", Some("Lunch")), ("notes", None)]);
        assert_eq!(
            Value::Object(picked),
            serde_json::json!({ "title": "Lunch" })
        );
    }
}
