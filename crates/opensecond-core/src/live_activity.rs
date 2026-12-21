//! Live activities: the live view of one scope's work (a task, or a room's turn) that a phone
//! keeps on its lock screen, updated by pushes while the app is closed.
//!
//! An activity is named by its [`ActivityKey`], shows a [`LiveActivityState`], and goes through
//! a start, updates and an end ([`LiveActivityEvent`]). A phone registers one token to start
//! activities with, and one token per activity to update it with ([`LiveActivityToken`]).
//! [`pace`] decides which changes are worth a push now: a change of status goes at once, and
//! the steps in between at most once every [`STEP_EVERY`].

use std::fmt;
use std::str::FromStr;

use jiff::{SignedDuration, Timestamp};

use crate::RoomId;
use crate::room_notifications::{HIDDEN_TITLE, NotificationPreview};
use crate::task::TaskId;

/// The least time between two pushes that only move an activity along its steps.
pub const STEP_EVERY: SignedDuration = SignedDuration::from_secs(15);

/// How long a finished activity stays on the lock screen.
pub const DONE_STAYS: SignedDuration = SignedDuration::from_mins(15);

/// How long an activity may go without a push before the phone shows it as out of date.
pub const STALE_AFTER: SignedDuration = SignedDuration::from_hours(1);

/// How long an activity's row is kept without a change: a phone ends an activity after eight
/// hours and takes it off the lock screen four hours later.
pub const FORGET_AFTER: SignedDuration = SignedDuration::from_hours(12);

/// How many activities the server starts on one phone at a time.
pub const MAX_STARTED: usize = 3;

/// The longest text in an activity, in characters: a push carries 4 KB in all.
pub const TEXT_LIMIT: usize = 160;

/// The scheme of the links an activity opens: the app's own.
const LINK_SCHEME: &str = "opensecond://";

/// What a phone sent for an activity that is not one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LiveActivityError {
    /// Not a live activity push token: an even number of hex digits, 64 to 1024.
    #[error("not a live activity token")]
    Token,
    /// Not an activity's key: `task-<id>` or `room-<id>`.
    #[error("not an activity key")]
    Key,
}

/// A phone's token for live activity pushes: hex digits, longer than a device token and of no
/// promised length.
#[derive(Clone, PartialEq, Eq)]
pub struct LiveActivityToken(String);

impl LiveActivityToken {
    /// The token the phone sent, if it is one.
    ///
    /// ```
    /// use opensecond_core::live_activity::LiveActivityToken;
    ///
    /// assert!(LiveActivityToken::parse(&"ab".repeat(80)).is_ok());
    /// assert!(LiveActivityToken::parse("not hex").is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// [`LiveActivityError::Token`].
    pub fn parse(token: &str) -> Result<Self, LiveActivityError> {
        let fits = (64..=1024).contains(&token.len())
            && token.len().is_multiple_of(2)
            && token.bytes().all(|b| b.is_ascii_hexdigit());
        fits.then(|| Self(token.to_owned()))
            .ok_or(LiveActivityError::Token)
    }

    /// The token as stored and sent to Apple.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for LiveActivityToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LiveActivityToken(..)")
    }
}

/// What an activity shows, as its name on the wire and in the database: `task-<id>` for a
/// task's work, `room-<id>` for a turn in a room without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActivityKey {
    /// A task's work.
    Task(TaskId),
    /// A turn in a room.
    Room(RoomId),
}

impl fmt::Display for ActivityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Task(task) => write!(f, "task-{}", task.get()),
            Self::Room(room) => write!(f, "room-{}", room.get()),
        }
    }
}

impl FromStr for ActivityKey {
    type Err = LiveActivityError;

    /// ```
    /// use opensecond_core::task::TaskId;
    /// use opensecond_core::live_activity::ActivityKey;
    ///
    /// assert_eq!("task-12".parse(), Ok(ActivityKey::Task(TaskId::new(12))));
    /// assert!("task-0".parse::<ActivityKey>().is_err());
    /// ```
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let id = |digits: &str| {
            digits
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| digits.parse::<i64>().ok())
                .flatten()
                .filter(|id| *id > 0)
                .ok_or(LiveActivityError::Key)
        };
        match text.split_once('-') {
            Some(("task", digits)) => Ok(Self::Task(TaskId::new(id(digits)?))),
            Some(("room", digits)) => Ok(Self::Room(RoomId::new(id(digits)?))),
            _ => Err(LiveActivityError::Key),
        }
    }
}

/// Where the work is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiveActivityStatus {
    /// It goes on.
    Working,
    /// It waits on the person.
    Waiting,
    /// It is finished.
    Done,
    /// It can't go on.
    Blocked,
}

impl LiveActivityStatus {
    /// Its word on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Blocked => "blocked",
        }
    }

    /// How an activity ranks against the phone's others: the highest is the one shown when
    /// only one fits.
    #[must_use]
    pub const fn relevance(self) -> u8 {
        match self {
            Self::Waiting => 100,
            Self::Blocked => 75,
            Self::Working => 50,
            Self::Done => 25,
        }
    }
}

/// What never changes about an activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveActivityAttributes {
    /// The room it opens.
    pub room: RoomId,
    /// Its thread's room, when the work has a thread.
    pub thread: Option<RoomId>,
    /// Its task, when it has one.
    pub task: Option<TaskId>,
    /// The name of the room the work belongs to.
    pub channel_title: String,
    /// Who does the work.
    pub agent_name: String,
}

impl LiveActivityAttributes {
    /// What a tap opens: the room itself (a thread's own room when there is one), or the task
    /// when it has no room of its own yet.
    #[must_use]
    pub fn link(&self) -> String {
        match (self.thread, self.task) {
            (None, Some(task)) => format!("{LINK_SCHEME}task/{}", task.get()),
            (thread, _) => format!(
                "{LINK_SCHEME}chat?room={}",
                thread.unwrap_or(self.room).get()
            ),
        }
    }

    /// These attributes with what `preview` hides taken out.
    #[must_use]
    pub fn shown(mut self, preview: NotificationPreview) -> Self {
        if preview == NotificationPreview::Hidden {
            HIDDEN_TITLE.clone_into(&mut self.channel_title);
            HIDDEN_TITLE.clone_into(&mut self.agent_name);
        }
        self
    }
}

/// What an activity shows now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveActivityState {
    /// The task's or room's title.
    pub title: String,
    /// The step it is on, or what it asks of the person.
    pub step: Option<String>,
    /// Where it is.
    pub status: LiveActivityStatus,
    /// Its steps: how many are done, and how many there are.
    pub steps: Option<(u32, u32)>,
}

impl LiveActivityState {
    /// This state with what `preview` hides taken out: anything but a full preview keeps only
    /// how far the work is, titled `room_title` (or the app's name when that is hidden too).
    #[must_use]
    pub fn shown(mut self, preview: NotificationPreview, room_title: &str) -> Self {
        match preview {
            NotificationPreview::Full => {}
            NotificationPreview::RoomOnly => {
                room_title.clone_into(&mut self.title);
                self.step = None;
            }
            NotificationPreview::Hidden => {
                HIDDEN_TITLE.clone_into(&mut self.title);
                self.step = None;
            }
        }
        self
    }
}

/// `text` on one line and at most [`TEXT_LIMIT`] characters, an ellipsis where it was cut.
///
/// ```
/// use opensecond_core::live_activity::short;
///
/// assert_eq!(short("Two\n  lines"), "Two lines");
/// assert_eq!(short(&"a".repeat(500)).chars().count(), 160);
/// ```
#[must_use]
pub fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= TEXT_LIMIT {
        return line;
    }
    let cut: String = line.chars().take(TEXT_LIMIT - 1).collect();
    format!("{}…", cut.trim_end())
}

/// What a push does to an activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveActivityEvent {
    /// Puts it on the phone.
    Start(LiveActivityAttributes),
    /// Shows its new state.
    Update,
    /// Ends it, and takes it off the lock screen at this time.
    End {
        /// When it goes.
        dismiss_at: Timestamp,
    },
}

/// One push to an activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveActivityPush {
    /// What it does.
    pub event: LiveActivityEvent,
    /// What the activity shows from then on.
    pub state: LiveActivityState,
    /// When the state was read: a phone drops a push older than the one it shows.
    pub at: Timestamp,
    /// The status changed, so it is delivered at once; a step moving along may wait for the
    /// phone's next wake.
    pub urgent: bool,
}

/// The last state pushed for an activity, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    /// The state.
    pub state: LiveActivityState,
    /// When.
    pub at: Timestamp,
}

/// What to do with an activity's new state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Push it now, as an [`urgent`](LiveActivityPush::urgent) push or not.
    Now {
        /// The status changed.
        urgent: bool,
    },
    /// Push whatever it is by then.
    At(Timestamp),
    /// The phones show it already.
    Same,
}

/// Whether `next` is pushed at `now`, `last` having been pushed before (none: nothing yet).
#[must_use]
pub fn pace(last: Option<&Pushed>, next: &LiveActivityState, now: Timestamp) -> Pace {
    let Some(last) = last else {
        return Pace::Now { urgent: true };
    };
    if last.state == *next {
        return Pace::Same;
    }
    if last.state.status != next.status {
        return Pace::Now { urgent: true };
    }
    match last.at.checked_add(STEP_EVERY) {
        Ok(due) if due > now => Pace::At(due),
        _ => Pace::Now { urgent: false },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    fn state(status: LiveActivityStatus, done: u32) -> LiveActivityState {
        LiveActivityState {
            title: "Move the store".to_owned(),
            step: Some(format!("Step {done}")),
            status,
            steps: Some((done, 7)),
        }
    }

    #[test]
    fn a_token_is_an_even_number_of_64_to_1024_hex_digits() {
        for good in [64, 160, 1024] {
            assert!(
                LiveActivityToken::parse(&"F".repeat(good)).is_ok(),
                "{good}"
            );
        }
        for bad in [0, 62, 65, 1026] {
            assert_eq!(
                LiveActivityToken::parse(&"f".repeat(bad)),
                Err(LiveActivityError::Token),
                "{bad}"
            );
        }
        assert!(LiveActivityToken::parse(&"xy".repeat(40)).is_err());
        let token = LiveActivityToken::parse(&"ab".repeat(40)).unwrap();
        assert_eq!(format!("{token:?}"), "LiveActivityToken(..)");
    }

    #[test]
    fn a_key_reads_back_as_it_is_written() {
        for key in [
            ActivityKey::Task(TaskId::new(12)),
            ActivityKey::Room(RoomId::new(3)),
        ] {
            assert_eq!(key.to_string().parse(), Ok(key));
        }
        for bad in [
            "", "task", "task-", "task--1", "task-+1", "room-0", "area-1",
        ] {
            assert_eq!(
                bad.parse::<ActivityKey>(),
                Err(LiveActivityError::Key),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_tap_opens_the_thread_the_task_or_the_room() {
        let mut attributes = LiveActivityAttributes {
            room: RoomId::new(4),
            thread: Some(RoomId::new(9)),
            task: Some(TaskId::new(12)),
            channel_title: "Northstar".to_owned(),
            agent_name: "Scout".to_owned(),
        };
        assert_eq!(attributes.link(), "opensecond://chat?room=9");
        attributes.thread = None;
        assert_eq!(attributes.link(), "opensecond://task/12");
        attributes.task = None;
        assert_eq!(attributes.link(), "opensecond://chat?room=4");
    }

    #[test]
    fn a_change_of_status_goes_at_once_and_steps_wait_their_turn() {
        use LiveActivityStatus::{Done, Waiting, Working};
        let first = state(Working, 1);
        assert_eq!(pace(None, &first, at(100)), Pace::Now { urgent: true });
        let last = Pushed {
            state: first.clone(),
            at: at(100),
        };
        assert_eq!(pace(Some(&last), &first, at(101)), Pace::Same);
        assert_eq!(
            pace(Some(&last), &state(Working, 2), at(101)),
            Pace::At(at(115))
        );
        assert_eq!(
            pace(Some(&last), &state(Working, 2), at(115)),
            Pace::Now { urgent: false }
        );
        for status in [Waiting, Done] {
            assert_eq!(
                pace(Some(&last), &state(status, 1), at(101)),
                Pace::Now { urgent: true }
            );
        }
    }

    #[test]
    fn a_preview_that_is_not_full_shows_no_title_or_step() {
        let attributes = LiveActivityAttributes {
            room: RoomId::new(4),
            thread: None,
            task: None,
            channel_title: "Northstar".to_owned(),
            agent_name: "Scout".to_owned(),
        };
        let working = state(LiveActivityStatus::Working, 2);
        let full = working
            .clone()
            .shown(NotificationPreview::Full, "Northstar");
        assert_eq!(full, working);
        let room = working
            .clone()
            .shown(NotificationPreview::RoomOnly, "Northstar");
        assert_eq!((room.title.as_str(), room.step), ("Northstar", None));
        assert_eq!(room.steps, Some((2, 7)));
        let hidden = working.shown(NotificationPreview::Hidden, "Northstar");
        assert_eq!((hidden.title.as_str(), hidden.step), ("OpenSecond", None));
        assert_eq!(
            attributes
                .clone()
                .shown(NotificationPreview::RoomOnly)
                .channel_title,
            "Northstar"
        );
        let hidden = attributes.shown(NotificationPreview::Hidden);
        assert_eq!(hidden.channel_title, "OpenSecond");
        assert_eq!(hidden.agent_name, "OpenSecond");
    }
}
