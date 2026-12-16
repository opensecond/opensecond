//! The calendar tools on a cloud calendar (ADR 0046 Section 5): when a Google Calendar or
//! Outlook connection is usable from the caller's Space, `calendar` and `add_event` go to it
//! through the connector library; with none, they go to the owner's Mac (`EventKit`, the Hands
//! device), as before. No data moves between them.

use jiff::{SignedDuration, Timestamp};
use opensecond_connector_core::{
    ActionConnector as _, ActionRequest, IngestConnector as _, SignalKind, TenantKey,
};
use opensecond_connector_google_calendar::{
    GoogleCalendarConnector, GoogleCalendarConnectorConfig, GoogleCalendarTargetConfig,
};
use opensecond_connector_outlook::{OutlookConnector, OutlookConnectorConfig, OutlookTargetConfig};
use opensecond_core::SpaceId;
use opensecond_db::StoredConnector;
use serde_json::{Value, json};

use super::ConnectionService;
use super::catalog::Source;

/// The connectors that are cloud calendars.
const CALENDARS: [&str; 2] = ["google-calendar", "outlook"];

/// An event to add: only the owner's, never with invitees.
#[derive(Clone, Debug, Default)]
pub struct NewEvent {
    /// Its title.
    pub title: String,
    /// When it starts (an instant with its offset).
    pub start: String,
    /// When it ends.
    pub end: String,
    /// Where.
    pub location: Option<String>,
    /// Notes.
    pub notes: Option<String>,
}

impl ConnectionService {
    /// The cloud calendar the Space `space` uses: the first signed-in Google Calendar or Outlook
    /// connection usable from it; none: the Mac's.
    pub(crate) async fn cloud_calendar(&self, space: SpaceId) -> Option<StoredConnector> {
        for stored in self.inner.connectors.list().await.ok()? {
            if !CALENDARS.contains(&stored.connector.as_str()) || stored.auth != "connected" {
                continue;
            }
            let Some(source) = Source::of(&stored.id) else {
                continue;
            };
            let paused = self
                .inner
                .store
                .state(&stored.id)
                .await
                .ok()
                .flatten()
                .is_some_and(|s| s.paused_at.is_some());
            if !paused && self.usable(&source, space).await.unwrap_or(false) {
                return Some(stored);
            }
        }
        None
    }

    /// The events of `stored` from now on, `days` ahead, one JSON line each.
    ///
    /// # Errors
    ///
    /// The connector's words.
    pub(crate) async fn calendar_upcoming(
        &self,
        stored: &StoredConnector,
        days: u32,
    ) -> Result<String, String> {
        let now = self.now();
        let until = now + SignedDuration::from_hours(24 * i64::from(days));
        let tenant = TenantKey::owner(stored.id.clone());
        let secrets = self.token_secrets();
        let endpoints = self.inner.broker.endpoints();
        let batch = if stored.connector == "outlook" {
            let config = OutlookConnectorConfig::new()
                .with_graph_base_url(&endpoints.graph_api)
                .with_tenant_target(
                    tenant.clone(),
                    OutlookTargetConfig::new().with_include_calendar(true),
                );
            let connector = OutlookConnector::new(config).map_err(|e| e.to_string())?;
            connector.pull(&tenant, None, &secrets).await
        } else {
            let config = GoogleCalendarConnectorConfig::new()
                .with_api_base_url(&endpoints.calendar_api)
                .with_tenant_target(
                    tenant.clone(),
                    GoogleCalendarTargetConfig::new().with_initial_time_min(now.to_string()),
                );
            let connector = GoogleCalendarConnector::new(config).map_err(|e| e.to_string())?;
            connector.pull(&tenant, None, &secrets).await
        }
        .map_err(|e| e.message)?;
        let from = now.as_second();
        let to = until.as_second();
        let mut events: Vec<&opensecond_connector_core::SignalEvent> = batch
            .events
            .iter()
            .filter(|e| e.kind == SignalKind::CalendarEvent)
            .filter(|e| (from..=to).contains(&e.occurred_at_utc.unix_secs()))
            .collect();
        events.sort_by_key(|e| e.occurred_at_utc.unix_secs());
        let lines: Vec<String> = events
            .iter()
            .map(|e| {
                let start = Timestamp::from_second(e.occurred_at_utc.unix_secs())
                    .map_or_default(|t| t.to_string());
                json!({
                    "title": e.body.lines().next().unwrap_or_default(),
                    "start": start,
                    "calendar": stored.label.clone().unwrap_or_else(|| stored.id.clone()),
                    "details": e.headers,
                })
                .to_string()
            })
            .collect();
        Ok(if lines.is_empty() {
            format!(
                "No events in the next {days} days ({}).",
                stored.label.as_deref().unwrap_or(&stored.id)
            )
        } else {
            lines.join("\n")
        })
    }

    /// Adds `event` to `stored`, the owner's only (no invitees); what to say.
    ///
    /// # Errors
    ///
    /// The connector's words.
    pub(crate) async fn calendar_add(
        &self,
        stored: &StoredConnector,
        event: &NewEvent,
    ) -> Result<String, String> {
        let tenant = TenantKey::owner(stored.id.clone());
        let secrets = self.token_secrets();
        let endpoints = self.inner.broker.endpoints();
        let key = format!("add-event-{}", self.now().as_nanosecond());
        let receipt = if stored.connector == "outlook" {
            let payload = json!({
                "subject": event.title,
                "start": { "dateTime": utc(&event.start)?, "timeZone": "UTC" },
                "end": { "dateTime": utc(&event.end)?, "timeZone": "UTC" },
                "location": { "displayName": event.location.clone().unwrap_or_default() },
                "body": { "contentType": "text", "content": event.notes.clone().unwrap_or_default() },
                "showAs": "busy",
            });
            let config = OutlookConnectorConfig::new()
                .with_graph_base_url(&endpoints.graph_api)
                .with_tenant_target(
                    tenant.clone(),
                    OutlookTargetConfig::new().with_include_calendar(true),
                );
            let connector = OutlookConnector::new(config).map_err(|e| e.to_string())?;
            let request = ActionRequest::new(tenant, key, "create_event", payload);
            connector.execute(&request, &secrets).await
        } else {
            let mut payload = json!({
                "summary": event.title,
                "start": { "dateTime": event.start },
                "end": { "dateTime": event.end },
                "transparency": "opaque",
            });
            if let Some(location) = &event.location {
                payload["location"] = Value::String(location.clone());
            }
            if let Some(notes) = &event.notes {
                payload["description"] = Value::String(notes.clone());
            }
            let config = GoogleCalendarConnectorConfig::new()
                .with_api_base_url(&endpoints.calendar_api)
                .with_tenant_target(tenant.clone(), GoogleCalendarTargetConfig::new());
            let connector = GoogleCalendarConnector::new(config).map_err(|e| e.to_string())?;
            let request = ActionRequest::new(tenant, key, "create_event", payload);
            connector.execute(&request, &secrets).await
        }
        .map_err(|e| e.message)?;
        Ok(format!(
            "Added \"{}\" to {} ({}).",
            event.title,
            stored.label.as_deref().unwrap_or(&stored.id),
            receipt.external_id.unwrap_or_default()
        ))
    }
}

/// `text` (an instant with its offset) in UTC, as Microsoft Graph takes it.
fn utc(text: &str) -> Result<String, String> {
    text.trim()
        .parse::<Timestamp>()
        .map(|t| t.strftime("%Y-%m-%dT%H:%M:%S").to_string())
        .map_err(|_| format!("{text} isn't a date-time with its offset"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn instants_go_to_graph_in_utc() {
        assert_eq!(
            super::utc("2026-12-17T09:30:00+03:00").unwrap(),
            "2026-12-17T06:30:00"
        );
        assert!(super::utc("tomorrow").is_err());
    }
}
