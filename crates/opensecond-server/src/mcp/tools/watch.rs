//! Pure Core watch-list, open-loop, and ultimate-concern MCP tools (`focus_set`, `focus_drop`,
//! `loop_set`, `close_loop`, `concern_set`), backed strictly by Core `settings` and `activity`.

#![expect(
    clippy::option_option,
    reason = "a partial change: left out is unchanged, null clears"
)]

use opensecond_api::ids::GoalId;
use opensecond_api::plan::{Concern, FocusEvent, FocusItem, FocusLink, Loop};
use opensecond_core::plan::{LOOPS_KEPT, TIMELINE_LINES};
use opensecond_db::{DbError, SettingKey, SettingStore};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::convert::{room_to_api, timestamp_to_api};

/// Deserializes a tri-state JSON patch field: omitted (`None`), explicit `null` (`Some(None)`),
/// or explicit value (`Some(Some(T))`).
fn patch<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::deserialize(deserializer)?))
}

/// The Focus watch items.
const FOCUS: SettingKey<Vec<FocusItem>> = SettingKey::new("focus");
/// The last Focus id handed out.
const FOCUS_SEQ: SettingKey<i64> = SettingKey::new("focusSeq");
/// The open loops, in the assistant's context.
const CONTEXT: SettingKey<StoredContext> = SettingKey::new("context");
/// The last loop id handed out.
const LOOP_SEQ: SettingKey<i64> = SettingKey::new("loopSeq");
/// The ultimate concern.
const CONCERN: SettingKey<Concern> = SettingKey::new("concern");

/// The assistant's context as stored: its loops beside what other areas keep there (its notes,
/// when the scout last read), which stay as they are.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct StoredContext {
    #[serde(default)]
    loops: Vec<Loop>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

async fn next_id(settings: &SettingStore, key: &SettingKey<i64>) -> Result<i64, DbError> {
    let id = settings.get(key).await?.unwrap_or(0) + 1;
    settings.set(key, &id).await?;
    Ok(id)
}

/// A Focus item's link.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct LinkArg {
    /// Thread, Watch, Loop, Ticket, PR, Person, Note, ...
    kind: String,
    /// Plain words.
    label: String,
}

/// A Focus item's section.
#[derive(Clone, Copy, Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SectionArg {
    /// It needs the user.
    NeedsYou,
    /// It moves.
    Moving,
    /// The user's own life.
    Personal,
    /// Nothing happens.
    Quiet,
}

impl SectionArg {
    const fn word(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Moving => "moving",
            Self::Personal => "personal",
            Self::Quiet => "quiet",
        }
    }
}

/// Adds or updates a watch item.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FocusSet;

/// `focus_set`'s arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct FocusSetArgs {
    /// The item to change (none: a new one, with title and line).
    #[garde(skip)]
    id: Option<i64>,
    /// Its title.
    #[garde(length(max = 200))]
    title: Option<String>,
    /// `needs_you`, moving, personal or quiet.
    #[garde(skip)]
    section: Option<SectionArg>,
    /// Where it stands now, one or two plain sentences.
    #[garde(length(max = 2000))]
    line: Option<String>,
    /// Its next step (null clears it).
    #[serde(default, deserialize_with = "patch")]
    #[garde(skip)]
    next: Option<Option<String>>,
    /// 1-3 short chips.
    #[garde(length(max = 4))]
    tags: Option<Vec<String>>,
    /// The goal it serves (null: none).
    #[serde(default, deserialize_with = "patch")]
    #[garde(skip)]
    goal: Option<Option<i64>>,
    /// The date the user parked it until (null brings it back).
    #[serde(default, deserialize_with = "patch")]
    #[garde(skip)]
    parked_until: Option<Option<String>>,
    /// Their reason, in a few words.
    #[serde(default, deserialize_with = "patch")]
    #[garde(skip)]
    parked_why: Option<Option<String>>,
    /// What it ties to.
    #[garde(length(max = 12))]
    links: Option<Vec<LinkArg>>,
    /// Only when the user asks to keep it.
    #[garde(skip)]
    pinned: Option<bool>,
    /// A short timeline line.
    #[garde(length(max = 500))]
    happened: Option<String>,
}

impl Tool for FocusSet {
    type Args = FocusSetArgs;

    fn name(&self) -> &'static str {
        "focus_set"
    }

    fn description(&self) -> &'static str {
        "Add a watch item (no id: title and line) or update one (id; fields left out stay). A watch \
         item is anything you keep an eye on behind the scenes; the user's projects and threads \
         are project_set and thread_open, not this. line: where it stands now. next: its next \
         step. goal: the goal id it serves. section: needs_you, moving, personal, quiet. \
         parked_until: the date the user parks it until (null brings it back), with parked_why. \
         tags: 1-3 chips. links: what it ties to. happened: a short timeline line. pinned: only \
         when the user asks to keep it."
    }

    async fn call(&self, ctx: &ToolContext, a: FocusSetArgs) -> Result<ToolOutput, ToolError> {
        let new = a.id.is_none();
        let parked = a.parked_until.clone().flatten().filter(|p| !p.is_empty());
        let settings = ctx.app.context().settings();
        let mut list = settings
            .get(&FOCUS)
            .await
            .map_err(ToolError::failed)?
            .unwrap_or_default();
        let now = timestamp_to_api(ctx.app.clock().now());
        let index = if let Some(id) = a.id.filter(|id| *id != 0) {
            list.iter()
                .position(|f| f.id == id)
                .ok_or_else(|| ToolError::refused(format!("no focus item {id}")))?
        } else {
            let (Some(title), Some(line)) = (
                a.title.clone().filter(|t| !t.is_empty()),
                a.line.clone().filter(|l| !l.is_empty()),
            ) else {
                return Err(ToolError::refused(
                    "a new item needs a title and a line".to_owned(),
                ));
            };
            let id = next_id(settings, &FOCUS_SEQ)
                .await
                .map_err(ToolError::failed)?;
            list.push(FocusItem {
                goal: None,
                parked_until: None,
                parked_why: None,
                id,
                title,
                section: a
                    .section
                    .map_or_else(|| "moving".to_owned(), |s| s.word().to_owned()),
                line,
                next: None,
                tags: Vec::new(),
                links: Vec::new(),
                pinned: false,
                since: now.clone(),
                at: now.clone(),
                timeline: Vec::new(),
            });
            list.len() - 1
        };
        let item = &mut list[index];
        apply_focus_args(item, a, now);
        let saved_id = item.id;
        let saved_title = item.title.clone();
        settings
            .set(&FOCUS, &list)
            .await
            .map_err(ToolError::failed)?;
        let activity = ctx.app.activity();
        if new {
            activity
                .note(format!("Keeping an eye on {saved_title}"))
                .await
                .map_err(ToolError::failed)?;
        }
        if let Some(parked) = parked {
            activity
                .note(format!(
                    "Parked {saved_title} until {}",
                    parked.chars().take(10).collect::<String>()
                ))
                .await
                .map_err(ToolError::failed)?;
        }
        Ok(ToolOutput::text(format!("Saved as #{saved_id}.")))
    }
}

fn apply_focus_args(item: &mut FocusItem, a: FocusSetArgs, now: opensecond_api::time::Timestamp) {
    if let Some(title) = a.title {
        item.title = title;
    }
    if let Some(section) = a.section {
        section.word().clone_into(&mut item.section);
    }
    if let Some(line) = a.line {
        item.line = line;
    }
    if let Some(next) = a.next {
        item.next = next;
    }
    if let Some(tags) = a.tags {
        item.tags = tags;
    }
    if let Some(links) = a.links {
        item.links = links
            .into_iter()
            .map(|l| FocusLink {
                kind: l.kind,
                label: l.label,
            })
            .collect();
    }
    if let Some(pinned) = a.pinned {
        item.pinned = pinned;
    }
    if let Some(goal) = a.goal {
        item.goal = goal.map(GoalId::new);
    }
    if let Some(until) = a.parked_until {
        item.parked_until = until;
    }
    if let Some(why) = a.parked_why {
        item.parked_why = why;
    }
    item.at = now.clone();
    if let Some(happened) = a.happened.filter(|h| !h.is_empty()) {
        item.timeline.insert(
            0,
            FocusEvent {
                at: now,
                text: happened,
            },
        );
        item.timeline.truncate(TIMELINE_LINES);
    }
}

/// Takes a watch item off the plan.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FocusDrop;

/// `focus_drop`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct FocusDropArgs {
    /// The item.
    #[garde(range(min = 1))]
    id: i64,
    /// The owner asked for it (a pinned item only then).
    #[serde(default)]
    #[garde(skip)]
    owner_asked: bool,
}

impl Tool for FocusDrop {
    type Args = FocusDropArgs;

    fn name(&self) -> &'static str {
        "focus_drop"
    }

    fn description(&self) -> &'static str {
        "Take a watch item off the plan when it is over or no longer matters. Pinned ones only \
         when the user asks (owner_asked: true)."
    }

    async fn call(&self, ctx: &ToolContext, a: FocusDropArgs) -> Result<ToolOutput, ToolError> {
        let settings = ctx.app.context().settings();
        let mut list = settings
            .get(&FOCUS)
            .await
            .map_err(ToolError::failed)?
            .unwrap_or_default();
        let item = list
            .iter()
            .find(|f| f.id == a.id)
            .ok_or_else(|| ToolError::refused(format!("no focus item {}", a.id)))?;
        if item.pinned && !a.owner_asked {
            return Err(ToolError::refused(format!(
                "\"{}\" is pinned by the person: drop it only when they ask (owner_asked: true)",
                item.title
            )));
        }
        list.retain(|f| f.id != a.id);
        settings
            .set(&FOCUS, &list)
            .await
            .map_err(ToolError::failed)?;
        Ok(ToolOutput::text("Dropped."))
    }
}

/// Keeps an open loop.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoopSet;

/// `loop_set`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct LoopSetArgs {
    /// The loop to change (none: a new one).
    #[garde(skip)]
    id: Option<i64>,
    /// Who it is about.
    #[garde(length(min = 1, max = 200))]
    who: String,
    /// What is open.
    #[garde(length(min = 1, max = 2000))]
    what: String,
    /// When it is due (a date, or null).
    #[serde(default, deserialize_with = "patch")]
    #[garde(skip)]
    due: Option<Option<String>>,
    /// Where it came from, in words.
    #[garde(length(max = 200))]
    source: Option<String>,
    /// The chat's id, so the user's reply there flags it maybe answered.
    #[garde(length(max = 200))]
    chat: Option<String>,
}

impl Tool for LoopSet {
    type Args = LoopSetArgs;

    fn name(&self) -> &'static str {
        "loop_set"
    }

    fn description(&self) -> &'static str {
        "Keep an open loop in your context: someone waiting on the user, a promise they made, a \
         deadline. New: no id. who, what, due (a date or null), source (where it came from), chat: \
         the chat's id, so their reply there flags it maybe answered."
    }

    async fn call(&self, ctx: &ToolContext, a: LoopSetArgs) -> Result<ToolOutput, ToolError> {
        let settings = ctx.app.context().settings();
        let mut context = settings
            .get(&CONTEXT)
            .await
            .map_err(ToolError::failed)?
            .unwrap_or_default();
        let now = timestamp_to_api(ctx.app.clock().now());
        let due = a.due.flatten();
        let known =
            a.id.filter(|id| *id != 0)
                .and_then(|id| context.loops.iter_mut().find(|l| l.id == id));
        let id = if let Some(known) = known {
            known.who = a.who;
            known.what = a.what;
            if due.is_some() {
                known.due = due;
            }
            if let Some(source) = a.source {
                known.source = source;
            }
            if a.chat.is_some() {
                known.chat = a.chat;
            }
            known.touched = Some(now);
            known.maybe = None;
            known.id
        } else {
            let id = next_id(settings, &LOOP_SEQ)
                .await
                .map_err(ToolError::failed)?;
            let api_room = room_to_api(ctx.room);
            context.loops.push(Loop {
                id,
                who: a.who,
                what: a.what,
                due,
                source: a.source.unwrap_or_default(),
                since: now,
                chat: a.chat.filter(|c| !c.is_empty()),
                touched: None,
                maybe: None,
                room: (!api_room.is_main()).then_some(api_room),
            });
            id
        };
        let excess = context.loops.len().saturating_sub(LOOPS_KEPT);
        context.loops.drain(..excess);
        settings
            .set(&CONTEXT, &context)
            .await
            .map_err(ToolError::failed)?;
        Ok(ToolOutput::text(format!("Loop #{id}.")))
    }
}

/// Closes an open loop.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CloseLoop;

/// `close_loop`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct CloseLoopArgs {
    /// The loop.
    #[garde(skip)]
    id: i64,
}

impl Tool for CloseLoop {
    type Args = CloseLoopArgs;

    fn name(&self) -> &'static str {
        "close_loop"
    }

    fn description(&self) -> &'static str {
        "Close an open loop that is done or no longer matters."
    }

    async fn call(&self, ctx: &ToolContext, a: CloseLoopArgs) -> Result<ToolOutput, ToolError> {
        let settings = ctx.app.context().settings();
        let mut context = settings
            .get(&CONTEXT)
            .await
            .map_err(ToolError::failed)?
            .unwrap_or_default();
        context.loops.retain(|l| l.id != a.id);
        settings
            .set(&CONTEXT, &context)
            .await
            .map_err(ToolError::failed)?;
        Ok(ToolOutput::text("Closed."))
    }
}

/// Saves the ultimate concern.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConcernSet;

/// `concern_set`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ConcernSetArgs {
    /// What it is.
    #[garde(length(min = 1, max = 300))]
    title: String,
    /// Why.
    #[garde(length(min = 1, max = 2000))]
    why: String,
}

impl Tool for ConcernSet {
    type Args = ConcernSetArgs;

    fn name(&self) -> &'static str {
        "concern_set"
    }

    fn description(&self) -> &'static str {
        "Save the user's ultimate concern (the one thing all their goals serve, shown in their \
         weekly report), only as they state or confirm it."
    }

    async fn call(&self, ctx: &ToolContext, a: ConcernSetArgs) -> Result<ToolOutput, ToolError> {
        ctx.app
            .activity()
            .note(format!("Ultimate concern: {}", a.title))
            .await
            .map_err(ToolError::failed)?;
        ctx.app
            .context()
            .settings()
            .set(
                &CONCERN,
                &Concern {
                    title: a.title,
                    why: a.why,
                },
            )
            .await
            .map_err(ToolError::failed)?;
        Ok(ToolOutput::text("Saved."))
    }
}

/// Pure Core watch-list, open-loop, and ultimate-concern tool names owned by Core `settings`.
pub(crate) const CORE_WATCH_TOOLS: &[&str] = &[
    "focus_set",
    "focus_drop",
    "loop_set",
    "close_loop",
    "concern_set",
];

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    reg.register_room_eager(FocusSet, &[]);
    reg.register_room_eager(FocusDrop, &[]);
    reg.register_room_eager(LoopSet, &[]);
    reg.register_room_eager(CloseLoop, &[]);
    reg.register_room_eager(ConcernSet, &[]);
}
