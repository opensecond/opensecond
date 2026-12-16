//! The Goals Compass (`GET /api/goals/compass`): the owner's few ranked goals, each with what
//! serves it (its links to Spaces, Channels and task subtrees), its momentum week by week and
//! its open work, and the drift nudges raised when a goal that matters most stands still while
//! work goes elsewhere. Also the goal's own changes: its links
//! (`POST`/`PUT`/`DELETE /api/goals/{id}/links`), its deadline and snooze
//! (`PATCH /api/goals/{id}`), and a nudge's snooze (`POST /api/goals/{id}/nudge/snooze`).
//!
//! Every change is announced on `GET /api/live` as a `goals` event ([`GoalsEvent`]).

use serde::{Deserialize, Deserializer, Serialize};

use crate::ids::GoalId;
use crate::open_enum::open_enum;
use crate::plan::Concern;
use crate::task_actions::Edit;
use crate::time::{Day, Timestamp};

/// The named SSE event on `GET /api/live` sent when a goal, its links or its snooze change.
pub const GOALS_EVENT: &str = "goals";

/// A `goals` event: which goal changed (none: the whole list), and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalsEvent {
    /// The goal that changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_id: Option<GoalId>,
    /// `set`, `dropped`, `links` or `snoozed`.
    pub change: String,
}

open_enum! {
    /// What a goal link points at.
    pub enum GoalLinkKind {
        /// A Space: every task in it serves the goal.
        Space = "space",
        /// A Channel: every task made in or moved to it.
        Channel = "channel",
        /// A task: it and every task under it.
        Task = "task",
    }
}

open_enum! {
    /// How a goal moves.
    pub enum GoalHealth {
        /// A step this week.
        Moving = "moving",
        /// No step yet this week, but one last week (or it is new).
        Quiet = "quiet",
        /// No step this week nor last.
        Drifting = "drifting",
    }
}

/// A link of a goal, with what it points at by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalLinkRef {
    /// What it points at.
    pub target_kind: GoalLinkKind,
    /// The Space's, Channel's or task's id, as text.
    pub target_id: String,
    /// Its name: the Space's or Channel's name, or the task's title.
    pub name: String,
    /// A task's key, for a task link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The Space it is in (for a Space link, itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
}

/// A goal's steps week by week: every task done that serves it (tagged with it, or in a
/// linked Space, Channel or subtree).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalMomentum {
    /// Steps done this week.
    pub done_this_week: u32,
    /// Steps done last week.
    pub done_last_week: u32,
    /// Steps done in each of the last 8 weeks, oldest first, this week last.
    pub weekly_trend: Vec<u32>,
    /// Where each of those weeks starts.
    pub week_starts: Vec<Timestamp>,
    /// How it moves.
    pub health: GoalHealth,
}

/// One goal on the Compass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CompassGoal {
    /// Its id.
    pub id: GoalId,
    /// 1 matters most.
    pub rank: i32,
    /// Its title.
    pub title: String,
    /// The label under its ring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
    /// Why it matters.
    pub why: String,
    /// The assistant's line on how it goes this week.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Its deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Day>,
    /// Its drift nudges are hidden until then (a day or an instant).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudge_snoozed_until: Option<String>,
    /// What serves it.
    #[serde(default)]
    pub links: Vec<GoalLinkRef>,
    /// Its steps, week by week.
    pub momentum: GoalMomentum,
    /// The open tasks that serve it.
    pub open_tasks_count: u32,
    /// The nearest deadline among them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_deadline: Option<Day>,
}

/// A drift nudge: a goal that matters stands still while work goes elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DriftNudge {
    /// The goal.
    pub goal_id: GoalId,
    /// Why, in a line.
    pub reason: String,
    /// What to do about it, in a line.
    pub suggested_action: String,
    /// It can be snoozed (`POST /api/goals/{id}/nudge/snooze`).
    pub can_snooze: bool,
}

/// `GET /api/goals/compass`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalCompass {
    /// The ultimate concern, once the owner stated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultimate_concern: Option<Concern>,
    /// The goals, ranked.
    pub goals: Vec<CompassGoal>,
    /// The drift nudges in front of the owner now, the best ranked goal first.
    pub nudges: Vec<DriftNudge>,
    /// Where this week starts.
    pub week_start: Timestamp,
}

/// A target id given as text or as a number.
fn id_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Number(i64),
        Text(String),
    }
    Ok(match Id::deserialize(deserializer)? {
        Id::Number(n) => n.to_string(),
        Id::Text(text) => text.trim().to_owned(),
    })
}

/// One link to make or remove: `{ targetKind, targetId }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalLinkWrite {
    /// What it points at.
    pub target_kind: GoalLinkKind,
    /// The Space's, Channel's or task's id (a number, or its text).
    #[serde(deserialize_with = "id_text")]
    pub target_id: String,
}

/// `PUT /api/goals/{id}/links`: the goal's whole list of links.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalLinksPut {
    /// Every link it has from now on (empty: none).
    #[serde(default)]
    pub links: Vec<GoalLinkWrite>,
}

/// A goal's links, as they are now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalLinks {
    /// The goal.
    pub goal_id: GoalId,
    /// Its links.
    pub links: Vec<GoalLinkRef>,
}

/// `POST /api/goals/{id}/nudge/snooze`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SnoozeNudge {
    /// Hidden until then: a day (`2026-12-24`) or an instant (RFC 3339). Left out: a week from
    /// now.
    #[serde(default)]
    pub until: Option<String>,
}

/// `PATCH /api/goals/{id}`: each field given changes; `null` clears an optional one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GoalPatch {
    /// Its title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Why it matters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// 1 matters most; the others move down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<i64>,
    /// The label under its ring.
    #[serde(default, skip_serializing_if = "Edit::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    pub short: Edit<String>,
    /// Its deadline, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Edit::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<Day>))]
    pub deadline: Edit<Day>,
    /// Its drift nudges are hidden until then: a day or an instant.
    #[serde(default, skip_serializing_if = "Edit::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    pub nudge_snoozed_until: Edit<String>,
}

/// A Today group: the Space and its tasks on Today, ranked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TodaySpace {
    /// The Space.
    pub space_id: i64,
    /// Its name.
    pub name: String,
    /// Its tasks on Today, in Today's order.
    pub tasks: Vec<crate::ids::TaskId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_reads_its_target_as_text_or_a_number() {
        let link: GoalLinkWrite =
            serde_json::from_str(r#"{"targetKind":"space","targetId":4}"#).unwrap();
        assert_eq!(link.target_id, "4");
        assert_eq!(link.target_kind, GoalLinkKind::Space);
        let link: GoalLinkWrite =
            serde_json::from_str(r#"{"targetKind":"task","targetId":" 12 "}"#).unwrap();
        assert_eq!(link.target_id, "12");
    }

    #[test]
    fn a_patch_tells_left_out_from_cleared() {
        let patch: GoalPatch =
            serde_json::from_str(r#"{"deadline":"2027-01-31","nudgeSnoozedUntil":null}"#).unwrap();
        assert_eq!(patch.deadline, Edit::Set(Day::new("2027-01-31")));
        assert_eq!(patch.nudge_snoozed_until, Edit::Clear);
        assert_eq!(patch.short, Edit::Keep);
    }
}
