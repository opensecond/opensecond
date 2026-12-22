//! Runs: every turn of work on a task (one turn of a thread, or one worker session), so a
//! task's state is a fact, not a label. From its runs, a task's live state: running (a run is
//! open and started), queued (sent, waiting behind another turn), waiting (an action for the
//! person), between turns (its last turn ended a short while ago: it works on, waiting on
//! something, or it finished and its close is on the way), stalled (open, nothing running,
//! nothing asked), done or canceled.
//!
//! Between turns and stalled are told apart by the time since the last turn ended
//! ([`STALL_AFTER`] by default): a task whose last turn ended `STATUS: working: waiting for the
//! build` is between turns, waiting on the build, until that long has gone by with nothing run;
//! then it is stalled, and its assistant is woken for it once ([`stall_began`]). A turn that
//! ended `STATUS: done`, or with no status line, is between turns for as long: its end wakes
//! the assistant, who closes the task, and the task never shows stalled meanwhile.

use std::borrow::Cow;
use std::sync::LazyLock;

use jiff::{SignedDuration, Timestamp};
use regex::Regex;

use super::ask::plain_text;
use super::{Owner, RunId, Status, Task, TaskId};

/// What a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunKind {
    /// A turn of a thread or a runner session.
    Thread,
    /// A worker's session.
    Worker,
}

impl RunKind {
    /// Its word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Worker => "worker",
        }
    }

    /// The kind `word` names; anything else is a thread's turn.
    #[must_use]
    pub fn parse(word: &str) -> Self {
        if word == "worker" {
            Self::Worker
        } else {
            Self::Thread
        }
    }
}

/// One turn of work on a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Its id.
    pub id: RunId,
    /// The task it was for.
    pub task: Option<TaskId>,
    /// The machine it ran on (`worker` for a worker's).
    pub machine: String,
    /// Its thread, session or unit.
    pub thread: String,
    /// Its kind.
    pub kind: RunKind,
    /// What it was asked (400 characters at most).
    pub asked: Option<String>,
    /// When it was sent.
    pub requested: Option<Timestamp>,
    /// When it started.
    pub started: Option<Timestamp>,
    /// When it ended.
    pub ended: Option<Timestamp>,
    /// How it ended.
    pub outcome: Option<String>,
    /// Its last answer.
    pub last: Option<String>,
    /// Its status line.
    pub status_line: Option<String>,
    /// It was matched to its task by a guess.
    pub inferred: bool,
    /// Its end was applied to its task.
    pub applied: bool,
}

/// A run to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRun {
    /// Its task.
    pub task: TaskId,
    /// Its machine.
    pub machine: String,
    /// Its thread, session or unit.
    pub thread: String,
    /// Its kind.
    pub kind: RunKind,
    /// What it was asked.
    pub asked: Option<String>,
    /// It is already running (a worker's session), not only sent.
    pub started: bool,
}

/// Where a task stands now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiveState {
    /// A run is on.
    Running,
    /// Sent, waiting behind another turn.
    Queued,
    /// Waiting on the person.
    Waiting,
    /// Nothing runs, but its last turn ended a short while ago: saying it works on, waiting on
    /// something, or finished, its close on the way.
    Between,
    /// Open, with nothing running and nothing asked.
    Stalled,
    /// Not started.
    Todo,
    /// Parked until a day.
    Parked,
    /// Held by its parent, which waits on the person.
    Held,
    /// Done.
    Done,
    /// Put away.
    Canceled,
}

impl LiveState {
    /// Its word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Queued => "queued",
            Self::Waiting => "waiting",
            Self::Between => "between",
            Self::Stalled => "stalled",
            Self::Todo => "todo",
            Self::Parked => "parked",
            Self::Held => "held",
            Self::Done => "done",
            Self::Canceled => "canceled",
        }
    }
}

/// The run doing a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRun {
    /// Its machine.
    pub machine: String,
    /// That machine in words.
    pub place: String,
    /// Its thread, session or unit.
    pub thread: String,
    /// It is a worker's session.
    pub worker: bool,
    /// When it was sent.
    pub requested: Option<Timestamp>,
    /// When it started.
    pub started: Option<Timestamp>,
    /// The session whose transcript shows it ([`session_of`]).
    pub session: Option<String>,
    /// Its session's title, when known (the caller's: [`live_of`] leaves it out).
    pub title: Option<String>,
}

/// How a task's last run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveLast {
    /// When.
    pub ended: Option<Timestamp>,
    /// Its last line, plain.
    pub line: Option<String>,
}

/// A task's live state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    /// Where it stands.
    pub state: LiveState,
    /// Since when.
    pub since: Option<Timestamp>,
    /// Its run was matched by a guess.
    pub inferred: Option<bool>,
    /// The run doing it.
    pub run: Option<LiveRun>,
    /// Parked until.
    pub until: Option<String>,
    /// The parent holding it.
    pub by: Option<TaskId>,
    /// How its last run ended.
    pub last: Option<LiveLast>,
    /// Between turns or stalled: what its last turn said it waits on ([`waiting_on`]).
    pub waiting_on: Option<String>,
    /// Between turns or stalled: its last turn ended `STATUS: blocked`, and `waiting_on` is
    /// the blocker.
    pub blocked: bool,
    /// Stalled, its assistant woken for it, and still nothing run [`ALARM_AFTER`] later.
    pub alarm: bool,
    /// What does its work when no turn of its own runs: its task's marker (`watch:<id>`,
    /// `unit:<name>`). Never set while a run of its own is live: a session or a worker at work
    /// on the task is what the task shows, whatever marker it carries.
    pub runner: Option<String>,
}

impl Live {
    /// A live state with nothing more said about it.
    #[must_use]
    pub fn bare(state: LiveState) -> Self {
        Self {
            state,
            since: None,
            inferred: None,
            run: None,
            until: None,
            by: None,
            last: None,
            waiting_on: None,
            blocked: false,
            alarm: false,
            runner: None,
        }
    }
}

/// How long a task sits between turns, nothing run on it, before it is stalled (the default
/// of the server's setting).
pub const STALL_AFTER: SignedDuration = SignedDuration::from_mins(30);

/// How long after a stalled task's wake, nothing run, it shows its alarm.
pub const ALARM_AFTER: SignedDuration = SignedDuration::from_mins(15);

/// The most characters of [`waiting_on`]'s text.
pub const WAITING_ON_MAX: usize = 120;

/// The status line a run ended with: its own, else the last one of its answer (read by
/// [`crate::runner::status_line`]).
#[must_use]
pub fn turn_status(run: &Run) -> Option<StatusLine> {
    let line = run
        .status_line
        .clone()
        .or_else(|| run.last.as_deref().and_then(crate::runner::status_line))?;
    parse_status(&line)
}

/// What a `working` or `blocked` status line's text says the agent waits on, for `Waiting on
/// <it>`: without a leading "waiting for" or "waiting on" (or a bare "waiting", or the "on" of
/// `working on <it>`), a leading comma, markdown and extra spaces, and a final full stop; [`WAITING_ON_MAX`] characters at most, cut between
/// words. None when nothing is left.
#[must_use]
pub fn waiting_on(text: &str) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_start_matches([':', ',', ';', '-', '–', '—', ' ']);
    let lower = text.to_lowercase();
    let mut rest = text;
    for lead in [
        "waiting for ",
        "waiting on ",
        "waits for ",
        "waits on ",
        "waiting ",
        "on ",
    ] {
        if lower.starts_with(lead) && text.is_char_boundary(lead.len()) {
            rest = &text[lead.len()..];
            break;
        }
    }
    if lower == "waiting" {
        rest = "";
    }
    let rest = rest.trim().trim_end_matches('.').trim_end();
    if rest.is_empty() {
        return None;
    }
    if rest.chars().count() <= WAITING_ON_MAX {
        return Some(rest.to_owned());
    }
    let cut: String = rest.chars().take(WAITING_ON_MAX - 1).collect();
    let cut = cut
        .rfind(' ')
        .map_or(cut.as_str(), |space| &cut[..space])
        .trim_end_matches([',', ';', ':']);
    Some(format!("{cut}…"))
}

/// Whether a stalled `task` is the assistant's to carry on, so its stall wakes the assistant
/// and shows the alarm: the assistant's own work, not the person's to do, not a finding, and
/// not work a unit or a watch does (`runner`). Tracked work (done elsewhere) stays quiet,
/// unless its `last` run was a runner session's turn that ended ([`ran_in_a_session`]): then
/// the work was done here after all, and a task left open after it is the assistant's to close.
/// (A watch or a unit keeps carrying its task after a session's turn ends, so it stays quiet.)
#[must_use]
pub fn wakes_on_stall(task: &Task, last: Option<&Run>) -> bool {
    task.owner == Owner::Assistant
        && !task.finding
        && task.runner.is_none()
        && (!task.tracked || last.is_some_and(ran_in_a_session))
}

/// Whether `run` is a runner session's turn that ended.
#[must_use]
pub fn ran_in_a_session(run: &Run) -> bool {
    run.kind == RunKind::Thread
        && run.ended.is_some()
        && run.thread.starts_with(super::wire::RUNNER_SESSION_PREFIX)
}

/// A stalled task whose plan is all done (`done` of `total` steps, some at least) is between
/// turns until its stall clock (`live.since`) is `stall_after` old: its work is finished and
/// its close is on the way, so it doesn't show stalled the moment its last step is ticked.
/// After that it is stalled as any other ([`stall_began`] is unchanged).
pub fn finished_plan_waits(
    live: &mut Live,
    done: u32,
    total: u32,
    now: Timestamp,
    stall_after: SignedDuration,
) {
    if live.state == LiveState::Stalled
        && total > 0
        && done >= total
        && live
            .since
            .is_some_and(|since| now.duration_since(since) < stall_after)
    {
        live.state = LiveState::Between;
        live.alarm = false;
    }
}

/// When a stalled task's stall began: once [`STALL_AFTER`] (the server's `stall_after`) had
/// gone by since its `since`, nothing run. None for any other state, or with no `since`.
#[must_use]
pub fn stall_began(live: &Live, stall_after: SignedDuration) -> Option<Timestamp> {
    if live.state != LiveState::Stalled {
        return None;
    }
    live.since?.checked_add(stall_after).ok()
}

/// The news that wakes a stalled task's assistant: the task, how long nothing has run on it,
/// its last turn (whose: a runner session by id, title and machine, or its worker) and the
/// status line it ended with, and what the assistant can do. `session_title` is the last
/// turn's session's title, when known; `idle` how long it has been since `live.since`.
#[must_use]
pub fn stall_news(
    task: &Task,
    last: Option<&Run>,
    session_title: Option<&str>,
    idle: SignedDuration,
) -> String {
    let minutes = idle.as_mins().max(0);
    let head = format!(
        "Thread \"{}\" is stalled: marked working, and nothing has run on it for {minutes} minute{}.",
        task.title,
        if minutes == 1 { "" } else { "s" }
    );
    let turn = match last {
        Some(run) => {
            let whose = match run.kind {
                RunKind::Worker => "its worker's".to_owned(),
                RunKind::Thread => {
                    let named = session_title
                        .map(str::trim)
                        .filter(|title| !title.is_empty())
                        .map_or_else(String::new, |title| format!(" \"{title}\""));
                    format!(
                        "session {}{named} on {}",
                        run.thread,
                        place_of(&run.machine)
                    )
                }
            };
            let status = turn_status(run).map_or_else(
                || "with no STATUS line".to_owned(),
                |status| format!("\"{}\"", status.raw),
            );
            format!("Its last turn ({whose}) ended {status}.")
        }
        None => "It has had no turn.".to_owned(),
    };
    format!(
        "{head} {turn} Steer or resume it with thread_reply, open a new runner in it with \
         thread_open, ask the owner with thread_ask, or close it with thread_update. You hear \
         of this stall once."
    )
}

/// A machine in words, for the app: a worker runs on the server's own machine.
#[must_use]
pub fn place_of(machine: &str) -> String {
    if machine == RunKind::Worker.as_str() {
        "this machine".to_owned()
    } else {
        machine.to_owned()
    }
}

/// The session whose transcript shows `run`: a runner session's turn is its session (`r-...`);
/// a worker's run is its task's worker session (`w-<task>`), whose transcript is the turn files
/// this server keeps, so none for an `imported` one; none for a coding-thread app's turn, whose
/// steps this server doesn't keep.
#[must_use]
pub fn session_of(run: &Run, imported: bool) -> Option<String> {
    match run.kind {
        RunKind::Worker if !imported => run
            .task
            .map(|task| format!("{}{}", super::wire::WORKER_SESSION_PREFIX, task.get())),
        RunKind::Worker => None,
        RunKind::Thread => run
            .thread
            .starts_with(super::wire::RUNNER_SESSION_PREFIX)
            .then(|| run.thread.clone()),
    }
}

/// A pattern of this module's: none if it didn't compile (its tests say so), and then what it
/// would find isn't found.
fn rx(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static STATUS: LazyLock<Option<Regex>> =
    LazyLock::new(|| rx(r"(?i)STATUS:\s*(done|working|blocked|needs\s+\w+)\b\s*:?\s*([^\n]*)"));
static LINKS: LazyLock<Option<Regex>> =
    LazyLock::new(|| rx(r"(?:https?://|~/|\.{0,2}/[\w.-]+/)\S*"));
static HASHES: LazyLock<Option<Regex>> = LazyLock::new(|| rx(r"\b[0-9a-f]{7,40}\b"));
static COACHING: LazyLock<Option<Regex>> = LazyLock::new(|| rx(r"\A💬[^\n]*\n+"));
static STATUS_LINES: LazyLock<Option<Regex>> = LazyLock::new(|| rx(r"STATUS:[^\n]*"));
static ASK_TAIL: LazyLock<Option<Regex>> =
    LazyLock::new(|| rx(r"(?is)\s*End your reply with its STATUS line.*\z"));

/// `text` with `pattern`'s matches replaced (as is when the pattern is missing).
fn replace<'t>(
    pattern: &LazyLock<Option<Regex>>,
    text: &'t str,
    with: impl regex::Replacer,
) -> Cow<'t, str> {
    pattern
        .as_ref()
        .map_or(Cow::Borrowed(text), |re| re.replace_all(text, with))
}

/// A run's last status line (`STATUS: done`, `working: ...`, `blocked: ...`, `needs ...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusLine {
    /// `done`, `working`, `blocked` or `needs`.
    pub kind: String,
    /// What it says after the word.
    pub text: String,
    /// The line as written.
    pub raw: String,
}

/// The last `STATUS:` line of a run's answer.
#[must_use]
pub fn parse_status(text: &str) -> Option<StatusLine> {
    let caps = STATUS.as_ref()?.captures_iter(text).last()?;
    let word = caps[1].to_lowercase();
    Some(StatusLine {
        kind: if word.starts_with("needs") {
            "needs".to_owned()
        } else {
            word
        },
        text: caps[2].trim().replace(['*', '_', '`'], ""),
        raw: caps[0].trim().to_owned(),
    })
}

/// A run's answer as its task's page shows it: without the coaching line a turn may open with
/// (`💬 ...`) and without its `STATUS:` lines.
#[must_use]
pub fn answer_text(text: &str) -> String {
    let text = replace(&COACHING, text, "");
    replace(&STATUS_LINES, &text, "").into_owned()
}

/// What a run was asked, as its task's page shows it: without the closing instruction to end
/// the reply with a STATUS line.
#[must_use]
pub fn asked_text(text: &str) -> String {
    replace(&ASK_TAIL, text, "").into_owned()
}

/// A run's answer as one plain line for the app: no status lines, links, paths or commit
/// hashes; the first line with words, 200 characters at most.
#[must_use]
pub fn plain_line(text: &str) -> Option<String> {
    let text = replace(&STATUS, text, "");
    let text = plain_text(&text);
    let text = replace(&LINKS, &text, "");
    let text = replace(&HASHES, &text, |caps: &regex::Captures<'_>| {
        if caps[0].bytes().any(|b| b.is_ascii_digit()) {
            String::new()
        } else {
            caps[0].to_owned()
        }
    });
    let line = text
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|line| line.chars().any(char::is_alphanumeric))?;
    Some(line.chars().take(200).collect())
}

/// Where the end of a run closed as stale was taken from: the first of these there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EndFrom {
    /// The last event heard from its session (a thread's run).
    Heard,
    /// The last line its worker wrote in the task's history while it ran (a worker's run).
    AgentLine,
    /// When its task was done.
    DoneAt,
    /// When its task last changed.
    Updated,
    /// Nothing later is known: when it started.
    Opened,
}

impl EndFrom {
    /// In words, for the admin command's sample.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Heard => "its session's last event",
            Self::AgentLine => "its worker's last line",
            Self::DoneAt => "its task's done time",
            Self::Updated => "its task's last change",
            Self::Opened => "its start",
        }
    }
}

/// What is known of a stale run's end.
#[derive(Clone, Copy, Debug)]
pub struct EndClues<'a> {
    /// When its session was last heard of (a thread's run with a record of its session).
    pub heard: Option<Timestamp>,
    /// Its task's history lines its worker wrote, oldest first, with when (a worker's run; none
    /// for a thread's, whose lines are the assistant's like every other).
    pub agent_lines: &'a [(Timestamp, &'a str)],
    /// When the task's next run started, if one did: this one was over by then.
    pub next: Option<Timestamp>,
    /// When its task was done.
    pub done_at: Option<Timestamp>,
    /// When its task last changed.
    pub updated: Option<Timestamp>,
    /// Its last answer as known elsewhere (its session's record), for a run that has none.
    pub last: Option<&'a str>,
    /// Now.
    pub now: Timestamp,
}

/// A stale run's end, as [`stale_end`] finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleEnd {
    /// When it ended.
    pub at: Timestamp,
    /// Where that was taken from.
    pub from: EndFrom,
    /// Its answer, for a run that has none: its worker's last line while it ran, else the
    /// answer known elsewhere.
    pub last: Option<String>,
}

/// The end of a run with no process behind it any more, at its last known moment rather than
/// when it was noticed: the first of its session's last event, its worker's last line in the
/// task's history while it ran, its task's done time and its task's last change that is not
/// before it started; else its start. The end is never before its start, nor after now or the
/// start of the task's next run.
#[must_use]
pub fn stale_end(run: &Run, clues: &EndClues<'_>) -> StaleEnd {
    let opened = run
        .started
        .or(run.requested)
        .unwrap_or(Timestamp::UNIX_EPOCH);
    let ceiling = clues.next.map_or(clues.now, |next| next.min(clues.now));
    let ceiling = ceiling.max(opened);
    let within = |at: &Timestamp| *at >= opened && *at <= ceiling;
    let line = if run.kind == RunKind::Worker {
        clues.agent_lines.iter().rev().find(|(at, _)| within(at))
    } else {
        None
    };
    let after = |at: Option<Timestamp>| at.filter(|at| *at >= opened);
    let (at, from) = if let Some(heard) = clues.heard {
        (heard, EndFrom::Heard)
    } else if let Some((at, _)) = line {
        (*at, EndFrom::AgentLine)
    } else if let Some(done) = after(clues.done_at) {
        (done, EndFrom::DoneAt)
    } else if let Some(updated) = after(clues.updated) {
        (updated, EndFrom::Updated)
    } else {
        (opened, EndFrom::Opened)
    };
    let last = match &run.last {
        Some(_) => None,
        None => line
            .map(|(_, text)| (*text).to_owned())
            .or_else(|| clues.last.map(str::to_owned)),
    };
    StaleEnd {
        at: at.clamp(opened, ceiling),
        from,
        last,
    }
}

/// A task's live state from what is actually happening, first match wins: its own open turn or
/// worker session; its worker's unit; an action for the person; not started; parked; held by a
/// parent that waits on the person; else, when it is marked working, stalled.
///
/// With `stall_after` (a server that keeps plans), the stall clock starts at the later of its
/// last run's end and `worked`, when the assistant or its sessions last changed the task (its
/// history's last line of theirs that is not the server's bookkeeping; none: its creation). A
/// task whose last run ended is between turns, since that end, until the clock has run that
/// long, with what it waits on when it ended saying it works on (`STATUS: working`, or
/// `blocked`); after that it is stalled, and shows its alarm [`ALARM_AFTER`] after its stall began
/// ([`stall_began`]), when its assistant was woken.
///
/// `open` must be a run with a process behind it, and `task.worker` a worker that runs: a run
/// whose end was missed (its worker gone, its session over) is not work going on, so the
/// caller leaves it out, and the task falls through to its real status (stalled when it is
/// still marked working, done when done).
#[must_use]
pub fn live_of(
    task: &Task,
    open: Option<&Run>,
    last: Option<&Run>,
    parent: Option<&Task>,
    now: Timestamp,
    stall_after: Option<SignedDuration>,
    worked: Option<Timestamp>,
) -> Live {
    match task.status {
        Status::Done => return Live::bare(LiveState::Done),
        Status::Canceled => return Live::bare(LiveState::Canceled),
        _ => {}
    }
    let last_out = last.map(|run| LiveLast {
        ended: run.ended,
        line: run
            .last
            .as_deref()
            .and_then(|last| plain_line(&answer_text(last))),
    });
    if let Some(run) = open {
        return Live {
            state: if run.started.is_some() {
                LiveState::Running
            } else {
                LiveState::Queued
            },
            since: run.started.or(run.requested),
            inferred: Some(run.inferred),
            run: Some(LiveRun {
                machine: run.machine.clone(),
                place: place_of(&run.machine),
                thread: run.thread.clone(),
                worker: run.kind == RunKind::Worker,
                requested: run.requested,
                started: run.started,
                session: session_of(run, false),
                title: None,
            }),
            last: last_out,
            ..Live::bare(LiveState::Running)
        };
    }
    if let Some(unit) = &task.worker {
        return Live {
            since: Some(task.updated),
            run: Some(LiveRun {
                machine: RunKind::Worker.as_str().to_owned(),
                place: place_of(RunKind::Worker.as_str()),
                thread: unit.clone(),
                worker: true,
                requested: None,
                started: None,
                session: Some(format!(
                    "{}{}",
                    super::wire::WORKER_SESSION_PREFIX,
                    task.id.get()
                )),
                title: None,
            }),
            ..Live::bare(LiveState::Running)
        };
    }
    if task.status == Status::Waiting || task.action.is_some() {
        return Live {
            last: last_out,
            runner: task.runner.clone(),
            ..Live::bare(LiveState::Waiting)
        };
    }
    if task.status == Status::Todo {
        return Live {
            last: last_out,
            runner: task.runner.clone(),
            ..Live::bare(LiveState::Todo)
        };
    }
    if let Some(until) = &task.parked_until
        && until.as_str() > now.to_string().as_str()
    {
        return Live {
            until: Some(until.clone()),
            last: last_out,
            runner: task.runner.clone(),
            ..Live::bare(LiveState::Parked)
        };
    }
    if let Some(parent) = parent
        && (parent.status == Status::Waiting || parent.action.is_some())
    {
        return Live {
            by: Some(parent.id),
            last: last_out,
            runner: task.runner.clone(),
            ..Live::bare(LiveState::Held)
        };
    }
    let mut live = between_or_stalled(task, last, last_out, now, stall_after, worked);
    live.runner.clone_from(&task.runner);
    live
}

/// [`live_of`]'s last case: an open task with nothing running and nothing asked is stalled;
/// with `stall_after`, between turns first while its last run's end is recent.
fn between_or_stalled(
    task: &Task,
    last: Option<&Run>,
    last_out: Option<LiveLast>,
    now: Timestamp,
    stall_after: Option<SignedDuration>,
    worked: Option<Timestamp>,
) -> Live {
    let ended = last.and_then(|run| run.ended);
    let Some(stall_after) = stall_after else {
        return Live {
            since: ended.or(Some(task.updated)),
            last: last_out,
            ..Live::bare(LiveState::Stalled)
        };
    };
    // The stall clock: not the task's `updated`, which the server's own bookkeeping moves too.
    let clock = ended.max(worked).unwrap_or(task.created);
    let said = last
        .and_then(turn_status)
        .filter(|status| status.kind == "working" || status.kind == "blocked");
    let waiting = said.as_ref().and_then(|status| waiting_on(&status.text));
    let blocked = said.as_ref().is_some_and(|status| status.kind == "blocked");
    // A turn that just ended is between turns whatever it said (`STATUS: done`, no line at
    // all): its end is handed to the assistant, who closes the task or carries it on, and the
    // task is not stalled while that happens.
    if let Some(ended) = ended
        && now.duration_since(clock) < stall_after
    {
        return Live {
            since: Some(ended),
            last: last_out,
            waiting_on: waiting,
            blocked,
            ..Live::bare(LiveState::Between)
        };
    }
    let mut stalled = Live {
        since: Some(clock),
        last: last_out,
        waiting_on: waiting,
        blocked,
        ..Live::bare(LiveState::Stalled)
    };
    stalled.alarm = wakes_on_stall(task, last)
        && stall_began(&stalled, stall_after)
            .and_then(|began| began.checked_add(ALARM_AFTER).ok())
            .is_some_and(|alarm| now >= alarm);
    stalled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::tests::task;

    #[test]
    fn every_pattern_compiles() {
        assert!(STATUS.is_some(), "STATUS");
        assert!(LINKS.is_some(), "LINKS");
        assert!(HASHES.is_some(), "HASHES");
        assert!(COACHING.is_some(), "COACHING");
        assert!(STATUS_LINES.is_some(), "STATUS_LINES");
        assert!(ASK_TAIL.is_some(), "ASK_TAIL");
    }

    fn run(started: bool, ended: bool) -> Run {
        Run {
            id: RunId::new(1),
            task: Some(TaskId::new(1)),
            machine: "runner".to_owned(),
            thread: "r-1".to_owned(),
            kind: RunKind::Thread,
            asked: None,
            requested: Some(Timestamp::UNIX_EPOCH),
            started: started.then_some(Timestamp::UNIX_EPOCH),
            ended: ended.then_some(Timestamp::UNIX_EPOCH),
            outcome: None,
            last: Some("Fixed it in https://example.com/pr/3\nSTATUS: done".to_owned()),
            status_line: None,
            inferred: false,
            applied: false,
        }
    }

    #[test]
    fn what_happens_on_a_task_gives_its_state() {
        let now = Timestamp::UNIX_EPOCH;
        let mut t = task(1);
        t.status = Status::Working;
        assert_eq!(
            live_of(&t, Some(&run(true, false)), None, None, now, None, None).state,
            LiveState::Running
        );
        assert_eq!(
            live_of(&t, Some(&run(false, false)), None, None, now, None, None).state,
            LiveState::Queued
        );
        let stalled = live_of(&t, None, Some(&run(true, true)), None, now, None, None);
        assert_eq!(stalled.state, LiveState::Stalled);
        assert_eq!(stalled.last.unwrap().line.as_deref(), Some("Fixed it in"));
        let mut parent = task(2);
        parent.status = Status::Waiting;
        parent.action = Some("Approve".to_owned());
        assert_eq!(
            live_of(&t, None, None, Some(&parent), now, None, None).by,
            Some(TaskId::new(2))
        );
        t.status = Status::Todo;
        assert_eq!(
            live_of(&t, None, None, None, now, None, None).state,
            LiveState::Todo
        );
        t.status = Status::Done;
        assert_eq!(
            live_of(&t, None, None, None, now, None, None).state,
            LiveState::Done
        );
    }

    #[test]
    fn a_turn_going_on_runs_whatever_the_task_was_marked() {
        let now = Timestamp::UNIX_EPOCH;
        let open = run(true, false);
        let mut held = task(2);
        held.status = Status::Waiting;
        held.action = Some("Approve".to_owned());
        let mut t = task(1);
        t.status = Status::Todo;
        assert_eq!(
            live_of(&t, Some(&open), None, None, now, None, None).state,
            LiveState::Running,
            "still marked to do, a session already at work on it"
        );
        t.status = Status::Working;
        t.parked_until = Some("2999-01-01T00:00:00Z".to_owned());
        let live = live_of(&t, Some(&open), None, Some(&held), now, None, None);
        assert_eq!(live.state, LiveState::Running, "parked, its parent asking");
        assert_eq!(live.run.map(|r| r.thread).as_deref(), Some("r-1"));
    }

    fn at(ms: i64) -> Timestamp {
        Timestamp::from_millisecond(ms).unwrap()
    }

    fn minutes(n: i64) -> Timestamp {
        at(n * 60_000)
    }

    /// A turn that ended at minute 0 with `answer`.
    fn ended_with(answer: &str) -> Run {
        Run {
            ended: Some(minutes(0)),
            last: Some(answer.to_owned()),
            ..run(true, true)
        }
    }

    #[test]
    fn a_turn_that_ended_working_is_between_turns_then_stalled_then_alarmed() {
        let mut t = task(1);
        t.status = Status::Working;
        let last = ended_with("Pushed it.\nSTATUS: working: waiting for the merge queue");
        let after = Some(STALL_AFTER);
        let between = live_of(&t, None, Some(&last), None, minutes(29), after, None);
        assert_eq!(between.state, LiveState::Between);
        assert_eq!(between.since, Some(minutes(0)), "since the turn's end");
        assert_eq!(between.waiting_on.as_deref(), Some("the merge queue"));
        assert!(!between.blocked && !between.alarm);

        let stalled = live_of(&t, None, Some(&last), None, minutes(30), after, None);
        assert_eq!(stalled.state, LiveState::Stalled);
        assert_eq!(stalled.waiting_on.as_deref(), Some("the merge queue"));
        assert_eq!(stall_began(&stalled, STALL_AFTER), Some(minutes(30)));
        assert!(!stalled.alarm);
        assert!(live_of(&t, None, Some(&last), None, minutes(45), after, None).alarm);

        let open = run(true, false);
        let running = live_of(&t, Some(&open), Some(&last), None, minutes(45), after, None);
        assert_eq!(running.state, LiveState::Running, "a run on it clears it");
        assert_eq!(stall_began(&running, STALL_AFTER), None);

        assert_eq!(
            live_of(&t, None, Some(&last), None, minutes(1), None, None).state,
            LiveState::Stalled,
            "without the rule (plans off), as before"
        );
    }

    #[test]
    fn what_a_last_turn_says_decides_between_turns() {
        let mut t = task(1);
        t.status = Status::Working;
        let now = minutes(5);
        let after = Some(STALL_AFTER);
        let blocked = live_of(
            &t,
            None,
            Some(&ended_with("STATUS: blocked: **no key** for the store")),
            None,
            now,
            after,
            None,
        );
        assert_eq!(blocked.state, LiveState::Between);
        assert!(blocked.blocked);
        assert_eq!(blocked.waiting_on.as_deref(), Some("no key for the store"));

        let bare = live_of(
            &t,
            None,
            Some(&ended_with("STATUS: working")),
            None,
            now,
            after,
            None,
        );
        assert_eq!(
            (bare.state, bare.waiting_on),
            (LiveState::Between, None),
            "nothing said: no text"
        );

        for answer in [
            "Shipped.\nSTATUS: done",
            "No status line",
            "STATUS: needs you: a key",
        ] {
            let last = ended_with(answer);
            let live = live_of(&t, None, Some(&last), None, now, after, None);
            assert_eq!(
                (live.state, live.since),
                (LiveState::Between, Some(minutes(0))),
                "a turn that just ended hands off, whatever it said: {answer}"
            );
            assert_eq!(live.waiting_on, None, "{answer}");
            assert!(!live.blocked && !live.alarm, "{answer}");
            assert_eq!(stall_began(&live, STALL_AFTER), None, "{answer}");
            let live = live_of(&t, None, Some(&last), None, minutes(30), after, None);
            assert_eq!(live.state, LiveState::Stalled, "{answer}");
            assert_eq!(live.waiting_on, None, "{answer}");
            assert_eq!(
                stall_began(&live, STALL_AFTER),
                Some(minutes(30)),
                "{answer}"
            );
        }

        t.action = Some("Paste the key".to_owned());
        let asked = live_of(
            &t,
            None,
            Some(&ended_with("STATUS: needs you: a key")),
            None,
            now,
            after,
            None,
        );
        assert_eq!(
            asked.state,
            LiveState::Waiting,
            "an ask waits on the person"
        );
    }

    #[test]
    fn a_stalls_news_names_the_task_its_last_turn_and_what_to_do() {
        let mut t = task(12);
        t.title = "The lexer".to_owned();
        let last = ended_with("Pushed.\nSTATUS: working: waiting for the merge queue");
        let news = stall_news(
            &t,
            Some(&last),
            Some("Lexer work"),
            SignedDuration::from_mins(31),
        );
        assert!(
            news.starts_with(
                "Thread \"The lexer\" is stalled: marked working, and nothing has run on it for 31 minutes."
            ),
            "{news}"
        );
        assert!(
            news.contains(
                "Its last turn (session r-1 \"Lexer work\" on runner) ended \"STATUS: working: waiting for the merge queue\"."
            ),
            "{news}"
        );
        assert!(news.contains("thread_reply"), "{news}");
        assert!(news.contains("thread_open"), "{news}");
        assert!(news.contains("thread_ask"), "{news}");
        assert!(news.contains("thread_update"), "{news}");
        let worker = Run {
            kind: RunKind::Worker,
            last: Some("Drafted it".to_owned()),
            ..last
        };
        let news = stall_news(&t, Some(&worker), None, SignedDuration::from_mins(1));
        assert!(news.contains("for 1 minute."), "{news}");
        assert!(
            news.contains("(its worker's) ended with no STATUS line."),
            "{news}"
        );
        assert!(stall_news(&t, None, None, SignedDuration::ZERO).contains("It has had no turn."));
    }

    #[test]
    fn the_stall_clock_starts_at_the_later_of_the_last_turn_and_the_assistants_last_change() {
        let mut t = task(1);
        t.status = Status::Working;
        t.created = minutes(-600);
        t.updated = minutes(50);
        let last = ended_with("STATUS: working: the build");
        let after = Some(STALL_AFTER);
        let worked = Some(minutes(20));
        let between = live_of(&t, None, Some(&last), None, minutes(45), after, worked);
        assert_eq!(
            between.state,
            LiveState::Between,
            "the assistant's change at 20"
        );
        assert_eq!(between.since, Some(minutes(0)), "since the turn's end");
        let stalled = live_of(&t, None, Some(&last), None, minutes(50), after, worked);
        assert_eq!(stalled.state, LiveState::Stalled);
        assert_eq!(stall_began(&stalled, STALL_AFTER), Some(minutes(50)));
        let earlier = live_of(
            &t,
            None,
            Some(&last),
            None,
            minutes(45),
            after,
            Some(minutes(-5)),
        );
        assert_eq!(
            earlier.state,
            LiveState::Stalled,
            "a change before the turn's end"
        );
        assert_eq!(earlier.since, Some(minutes(0)));

        // No run: the assistant's last change, else its creation; never `updated`.
        let idle = live_of(&t, None, None, None, minutes(60), after, None);
        assert_eq!(idle.since, Some(minutes(-600)));
        let worked = live_of(&t, None, None, None, minutes(60), after, Some(minutes(40)));
        assert_eq!(stall_began(&worked, STALL_AFTER), Some(minutes(70)));
        assert!(!worked.alarm);
        assert_eq!(
            live_of(&t, None, None, None, minutes(60), None, None).since,
            Some(minutes(50)),
            "without plans, as before"
        );
    }

    #[test]
    fn only_the_assistants_own_work_shows_the_alarm() {
        let mut t = task(1);
        t.status = Status::Working;
        let last = ended_with("STATUS: working: the build");
        let after = Some(STALL_AFTER);
        assert!(wakes_on_stall(&t, Some(&last)));
        assert!(wakes_on_stall(&t, None));
        assert!(live_of(&t, None, Some(&last), None, minutes(60), after, None).alarm);
        let mut person = t.clone();
        person.owner = Owner::Person;
        let mut finding = t.clone();
        finding.finding = true;
        let mut watched = t.clone();
        watched.runner = Some("watch:3".to_owned());
        for other in [person, finding, watched] {
            assert!(!wakes_on_stall(&other, Some(&last)), "{other:?}");
            let live = live_of(&other, None, Some(&last), None, minutes(60), after, None);
            assert_eq!(live.state, LiveState::Stalled, "still stalled: {other:?}");
            assert!(!live.alarm, "{other:?}");
        }
    }

    #[test]
    fn a_live_session_wins_over_a_watch_marker() {
        let now = minutes(10);
        let mut t = task(1);
        t.status = Status::Working;
        t.runner = Some("watch:3".to_owned());
        // A runner session at work on the watched task: the task runs, on that session.
        let open = run(true, false);
        let live = live_of(&t, Some(&open), None, None, now, Some(STALL_AFTER), None);
        assert_eq!(live.state, LiveState::Running);
        assert_eq!(live.run.as_ref().map(|r| r.thread.as_str()), Some("r-1"));
        assert_eq!(live.runner, None, "never masked by the marker");
        // Its worker's unit at work: the same.
        let mut unit = t.clone();
        unit.worker = Some("opensecond-worker-1".to_owned());
        let working = live_of(&unit, None, None, None, now, Some(STALL_AFTER), None);
        assert_eq!(working.state, LiveState::Running);
        assert_eq!(working.runner, None);
        // Nothing of its own runs: the marker says what carries it.
        let quiet = live_of(&t, None, None, None, now, Some(STALL_AFTER), None);
        assert_eq!(quiet.runner.as_deref(), Some("watch:3"));
        assert_ne!(quiet.state, LiveState::Running);
        t.status = Status::Waiting;
        let asks = live_of(&t, None, None, None, now, Some(STALL_AFTER), None);
        assert_eq!(asks.state, LiveState::Waiting);
        assert_eq!(asks.runner.as_deref(), Some("watch:3"));
    }

    #[test]
    fn tracked_work_wakes_only_once_a_runner_session_ran_it() {
        let mut t = task(1);
        t.status = Status::Working;
        t.tracked = true;
        let after = Some(STALL_AFTER);
        // Done elsewhere: no run, or a coding-thread app's turn, stays quiet.
        let elsewhere = Run {
            machine: "laptop".to_owned(),
            thread: "019a-thread".to_owned(),
            ..ended_with("STATUS: done")
        };
        for last in [None, Some(&elsewhere)] {
            assert!(!wakes_on_stall(&t, last), "{last:?}");
            let live = live_of(&t, None, last, None, minutes(60), after, None);
            assert_eq!(live.state, LiveState::Stalled);
            assert!(!live.alarm, "{last:?}");
        }
        // A runner session's turn ended on it, and it was left open: the safety net.
        let session = ended_with("Merged.\nSTATUS: done");
        assert!(ran_in_a_session(&session));
        assert!(wakes_on_stall(&t, Some(&session)));
        let between = live_of(&t, None, Some(&session), None, minutes(10), after, None);
        assert_eq!(between.state, LiveState::Between, "handing off first");
        let stalled = live_of(&t, None, Some(&session), None, minutes(30), after, None);
        assert_eq!(stalled.state, LiveState::Stalled);
        assert_eq!(stall_began(&stalled, STALL_AFTER), Some(minutes(30)));
        assert!(live_of(&t, None, Some(&session), None, minutes(45), after, None).alarm);
        // A session's turn still going is not one that ran it.
        assert!(!ran_in_a_session(&run(true, false)));
        let worker = Run {
            kind: RunKind::Worker,
            ..session
        };
        assert!(
            !ran_in_a_session(&worker),
            "a worker's run is not a session's"
        );
    }

    #[test]
    fn a_finished_plan_is_between_turns_until_its_stall_clock_runs_out() {
        let mut t = task(1);
        t.status = Status::Working;
        t.created = minutes(-600);
        // Its last step ticked at minute 40, with no run on it.
        let worked = Some(minutes(40));
        let after = Some(STALL_AFTER);
        let fresh = live_of(&t, None, None, None, minutes(45), after, worked);
        assert_eq!(fresh.state, LiveState::Stalled, "nothing ended: stalled");
        let mut finished = fresh.clone();
        finished_plan_waits(&mut finished, 4, 4, minutes(45), STALL_AFTER);
        assert_eq!(
            (finished.state, finished.since),
            (LiveState::Between, Some(minutes(40)))
        );
        assert_eq!(stall_began(&finished, STALL_AFTER), None);
        for (done, total) in [(3, 4), (0, 0)] {
            let mut open = fresh.clone();
            finished_plan_waits(&mut open, done, total, minutes(45), STALL_AFTER);
            assert_eq!(open.state, LiveState::Stalled, "{done} of {total}");
        }
        let mut late = live_of(&t, None, None, None, minutes(70), after, worked);
        finished_plan_waits(&mut late, 4, 4, minutes(70), STALL_AFTER);
        assert_eq!(late.state, LiveState::Stalled, "once the clock ran out");
        assert_eq!(stall_began(&late, STALL_AFTER), Some(minutes(70)));
        let mut running = live_of(
            &t,
            Some(&run(true, false)),
            None,
            None,
            minutes(45),
            after,
            worked,
        );
        finished_plan_waits(&mut running, 4, 4, minutes(45), STALL_AFTER);
        assert_eq!(
            running.state,
            LiveState::Running,
            "only a stalled task changes"
        );
    }

    #[test]
    fn real_status_lines_say_what_they_wait_on() {
        for (answer, kind, waits) in [
            (
                "STATUS: working: merge queue (#10, #17), then deploy",
                "working",
                Some("merge queue (#10, #17), then deploy"),
            ),
            (
                "STATUS: working: waiting on the Mac being idle",
                "working",
                Some("the Mac being idle"),
            ),
            ("**STATUS: working** — tests", "working", Some("tests")),
            (
                "STATUS: blocked: needs the certificate",
                "blocked",
                Some("needs the certificate"),
            ),
            ("Done for now.\n\n**STATUS: working**", "working", None),
            ("STATUS: working on the queue", "working", Some("the queue")),
            ("STATUS: working, waiting for CI", "working", Some("CI")),
        ] {
            let status = turn_status(&ended_with(answer)).unwrap();
            assert_eq!(status.kind, kind, "{answer}");
            assert_eq!(waiting_on(&status.text).as_deref(), waits, "{answer}");
        }
    }

    #[test]
    fn what_a_turn_waits_on_is_cleaned_up() {
        assert_eq!(
            waiting_on("Waiting for the merge queue.").as_deref(),
            Some("the merge queue")
        );
        assert_eq!(waiting_on("waiting on  CI").as_deref(), Some("CI"));
        assert_eq!(
            waiting_on("- the build to finish").as_deref(),
            Some("the build to finish")
        );
        assert_eq!(waiting_on("waiting"), None);
        assert_eq!(waiting_on("  "), None);
        let long = waiting_on(&"word ".repeat(40)).unwrap();
        assert!(long.chars().count() <= WAITING_ON_MAX, "{long}");
        assert!(long.ends_with("word…"), "cut between words: {long}");
        let status = turn_status(&ended_with(
            "Did it\nSTATUS: working: waiting for review\nbye",
        ));
        assert_eq!(
            status.map(|s| s.text).as_deref(),
            Some("waiting for review")
        );
    }

    fn clues<'a>(lines: &'a [(Timestamp, &'a str)]) -> EndClues<'a> {
        EndClues {
            heard: None,
            agent_lines: lines,
            next: None,
            done_at: Some(at(9_000)),
            updated: Some(at(9_500)),
            last: None,
            now: at(10_000),
        }
    }

    fn stale_worker() -> Run {
        Run {
            kind: RunKind::Worker,
            started: Some(at(1_000)),
            requested: Some(at(1_000)),
            last: None,
            ..run(true, false)
        }
    }

    #[test]
    fn a_stale_workers_end_is_its_last_line_while_it_ran() {
        let lines = [
            (at(500), "an earlier run's line"),
            (at(3_000), "Drafted it"),
            (at(4_000), "Posted the draft"),
            (at(6_000), "the next run's line"),
        ];
        let end = stale_end(
            &stale_worker(),
            &EndClues {
                next: Some(at(5_000)),
                ..clues(&lines)
            },
        );
        assert_eq!(end.at, at(4_000));
        assert_eq!(end.from, EndFrom::AgentLine);
        assert_eq!(end.last.as_deref(), Some("Posted the draft"));
    }

    #[test]
    fn with_no_line_a_stale_run_ends_when_its_task_did() {
        let end = stale_end(&stale_worker(), &clues(&[]));
        assert_eq!((end.at, end.from), (at(9_000), EndFrom::DoneAt));
        assert_eq!(end.last, None);
        let open = stale_end(
            &stale_worker(),
            &EndClues {
                done_at: None,
                ..clues(&[])
            },
        );
        assert_eq!((open.at, open.from), (at(9_500), EndFrom::Updated));
        let next = stale_end(
            &stale_worker(),
            &EndClues {
                next: Some(at(2_000)),
                ..clues(&[])
            },
        );
        assert_eq!(next.at, at(2_000), "never after the next run's start");
        let before = stale_end(
            &stale_worker(),
            &EndClues {
                done_at: Some(at(10)),
                updated: Some(at(20)),
                ..clues(&[])
            },
        );
        assert_eq!((before.at, before.from), (at(1_000), EndFrom::Opened));
    }

    #[test]
    fn a_stale_threads_end_is_its_sessions_last_event() {
        let mut thread = stale_worker();
        thread.kind = RunKind::Thread;
        let lines = [(at(3_000), "not a thread's line")];
        let end = stale_end(
            &thread,
            &EndClues {
                heard: Some(at(2_000)),
                last: Some("Done it"),
                ..clues(&lines)
            },
        );
        assert_eq!((end.at, end.from), (at(2_000), EndFrom::Heard));
        assert_eq!(end.last.as_deref(), Some("Done it"));
        let later = stale_end(
            &thread,
            &EndClues {
                heard: Some(at(20_000)),
                ..clues(&[])
            },
        );
        assert_eq!(later.at, at(10_000), "never after now");
    }

    #[test]
    fn a_run_opens_its_session_when_this_server_keeps_its_transcript() {
        let thread = run(true, false);
        assert_eq!(session_of(&thread, false).as_deref(), Some("r-1"));
        assert_eq!(session_of(&thread, true).as_deref(), Some("r-1"));
        let app = Run {
            thread: "0a1b-c2d3".to_owned(),
            ..run(true, false)
        };
        assert_eq!(session_of(&app, false), None);
        let worker = stale_worker();
        assert_eq!(session_of(&worker, false).as_deref(), Some("w-1"));
        assert_eq!(
            session_of(&worker, true),
            None,
            "an imported worker's turns aren't here"
        );
    }

    #[test]
    fn a_runs_answer_loses_its_coaching_line_and_status_lines() {
        assert_eq!(
            answer_text("💬 Keep it short\n\nFixed the login.\nSTATUS: done: shipped\nMore"),
            "Fixed the login.\n\nMore"
        );
        assert_eq!(
            answer_text("Said 💬 here\nSTATUS: working"),
            "Said 💬 here\n",
            "only a first line that opens with it is coaching"
        );
        assert_eq!(answer_text(""), "");
    }

    #[test]
    fn what_a_run_was_asked_loses_the_status_instruction() {
        assert_eq!(
            asked_text("Check the build.\n\nend your reply with its STATUS line:\nSTATUS: done"),
            "Check the build."
        );
        assert_eq!(asked_text("Nothing to cut"), "Nothing to cut");
    }

    #[test]
    fn a_status_line_is_read_from_the_end() {
        let status =
            parse_status("STATUS: working: on it\nmore\nSTATUS: blocked: **no key**").unwrap();
        assert_eq!(status.kind, "blocked");
        assert_eq!(status.text, "no key");
        assert_eq!(parse_status("no status").map(|s| s.kind), None);
    }
}
