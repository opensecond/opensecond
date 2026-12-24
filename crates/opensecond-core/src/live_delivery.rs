//! Pure SSE reply delivery mode, typing heartbeat cadence, hint sanitization, and step debounce
//! rules (zero I/O, deterministic under explicit millisecond timestamps).

use std::collections::BTreeMap;
use std::time::Duration;

use crate::guard::key_mask::mask as mask_secrets;

/// Query protocol version where buffered typing delivery is enabled by default.
pub const LIVE_STREAM_V5: u8 = 5;

/// How often an active buffered turn emits a lightweight `event: typing` heartbeat.
pub const TYPING_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(4);

/// Milliseconds equivalent of [`TYPING_HEARTBEAT_INTERVAL`].
pub const TYPING_HEARTBEAT_INTERVAL_MS: u64 = 4_000;

/// Coalescing debounce window for rapid `event: step` updates in buffered mode.
pub const STEP_DEBOUNCE_WINDOW: Duration = Duration::from_millis(500);

/// Milliseconds equivalent of [`STEP_DEBOUNCE_WINDOW`].
pub const STEP_DEBOUNCE_WINDOW_MS: u64 = 500;

/// Maximum visible characters retained in a sanitized typing hint.
pub const MAX_TYPING_HINT_CHARS: usize = 80;

/// Maximum visible characters retained in a single plain thinking step label.
pub const MAX_THINKING_STEP_CHARS: usize = 120;

/// Maximum plain thinking steps emitted in a single frame.
pub const MAX_THINKING_STEPS: usize = 16;

/// File extensions treated as raw code/data filenames and rejected from calm thinking UI.
const RAW_FILE_EXTENSIONS: &[&str] = &[
    ".json", ".jsonl", ".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".py", ".sh", ".toml",
    ".yaml", ".yml", ".sql", ".db", ".sqlite", ".env", ".lock", ".log", ".tmp", ".cfg", ".ini",
    ".md",
];

/// Reply delivery mode selected for `GET /api/live`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeliveryMode {
    /// Legacy incremental `delta`/`think` streaming mode.
    Streaming,
    /// Buffered single-message delivery with `typing` heartbeats and debounced steps.
    Buffered,
}

impl DeliveryMode {
    /// Canonical lowercase wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Buffered => "buffered",
        }
    }

    /// Parses a `?delivery=` query parameter value (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "streaming" => Some(Self::Streaming),
            "buffered" => Some(Self::Buffered),
            _ => None,
        }
    }
}

/// Resolved live stream protocol settings for a `GET /api/live` connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResolvedLiveStream {
    /// Effective protocol version (`2..=5`).
    pub version: u8,
    /// Whether text/thinking deltas are buffered server-side and replaced with `typing` events.
    pub buffered: bool,
}

/// Resolves optional `?v=` and `?delivery=` query parameters into either `None` (legacy v1
/// unnamed `LiveEvent` stream) or a sequenced [`ResolvedLiveStream`].
///
/// Rules:
/// - `v = None`, `delivery = None | Some(Streaming)` -> `None` (v1 stream unchanged).
/// - `v = None`, `delivery = Some(Buffered)` -> `Some(v5, buffered: true)`.
/// - `v = 2..=4` -> keeps `version = v`, buffered only when `delivery == Some(Buffered)`.
/// - `v >= 5` -> clamps to `version = 5`, buffered unless `delivery == Some(Streaming)`.
/// - Any other version (`0`, `1`) -> `None` (v1 stream unchanged).
#[must_use]
pub const fn resolve_live_stream(
    version: Option<u8>,
    delivery: Option<DeliveryMode>,
) -> Option<ResolvedLiveStream> {
    match (version, delivery) {
        (None, Some(DeliveryMode::Buffered)) => Some(ResolvedLiveStream {
            version: LIVE_STREAM_V5,
            buffered: true,
        }),
        (Some(v @ 2..=4), delivery) => Some(ResolvedLiveStream {
            version: v,
            buffered: matches!(delivery, Some(DeliveryMode::Buffered)),
        }),
        (Some(v), delivery) if v >= LIVE_STREAM_V5 => Some(ResolvedLiveStream {
            version: LIVE_STREAM_V5,
            buffered: !matches!(delivery, Some(DeliveryMode::Streaming)),
        }),
        _ => None,
    }
}

/// High-level typing state advertised to buffered SSE clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypingState {
    /// Reasoning or awaiting the next model/tool step.
    Thinking,
    /// Running a tool, helper subagent, or external check.
    Tooling,
    /// Composing reply text (buffered server-side until complete).
    Composing,
    /// Turn ended or became idle.
    Idle,
}

impl TypingState {
    /// Canonical lowercase wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Thinking => "thinking",
            Self::Tooling => "tooling",
            Self::Composing => "composing",
            Self::Idle => "idle",
        }
    }
}

/// State of a plain human-readable thinking step derived from explicit plan steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThinkingStepPhase {
    /// Completed plan step.
    Done,
    /// Active plan step in progress.
    Doing,
    /// Pending plan step not yet started.
    Todo,
}

impl ThinkingStepPhase {
    /// Canonical lowercase wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Doing => "doing",
            Self::Todo => "todo",
        }
    }
}

/// Pure plain human-readable step line carried on typing and live plan payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThinkingStepFrame {
    /// Stable identifier within the thinking feed.
    pub id: String,
    /// Sanitized plain label (never raw tool names, filenames, or JSON).
    pub label: String,
    /// Current step state (`done`, `doing`, `todo`).
    pub state: ThinkingStepPhase,
}

/// Compact checklist progress carried on a typing event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TypingPlanProgress {
    /// Completed items.
    pub done: u32,
    /// Total non-skipped items.
    pub total: u32,
}

/// Pure typing heartbeat/transition event payload produced by [`BufferedRelayTracker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypingFrame {
    /// Server turn id.
    pub turn: u64,
    /// Monotonic sequence number associated with this frame.
    pub seq: u64,
    /// Agent identifier (`"main"` when unspecified).
    pub agent_id: String,
    /// Display name of the agent.
    pub agent_name: String,
    /// Current typing phase.
    pub state: TypingState,
    /// Optional calm single-line hint (sanitized, secret-masked, no raw args).
    pub hint: Option<String>,
    /// ISO-8601 timestamp when the turn began.
    pub started_at: String,
    /// Optional checklist progress.
    pub plan: Option<TypingPlanProgress>,
    /// Plain human-readable step lines derived strictly from explicit plan steps.
    pub thinking_steps: Vec<ThinkingStepFrame>,
}

/// Verb prefixes that indicate tool/external work rather than pure reasoning.
const TOOL_HINT_VERBS: &[&str] = &[
    "reading",
    "editing",
    "writing",
    "searching",
    "checking",
    "running",
    "looking",
    "fetching",
    "comparing",
    "opening",
    "inspecting",
    "browsing",
    "calling",
    "updating",
    "creating",
    "deleting",
    "building",
    "testing",
    "listing",
    "scanning",
    "syncing",
    "sending",
];

/// Determines whether a `doing` line represents tool work rather than idle reasoning.
#[must_use]
pub fn is_tool_doing_hint(doing: Option<&str>) -> bool {
    let Some(raw) = doing.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    TOOL_HINT_VERBS.iter().any(|verb| {
        lower == *verb
            || lower
                .strip_prefix(verb)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with(':'))
    })
}

/// Derives the calm [`TypingState`] for an active turn.
#[must_use]
pub fn derive_typing_state(
    has_text: bool,
    has_running_tool: bool,
    doing: Option<&str>,
) -> TypingState {
    if has_text {
        TypingState::Composing
    } else if has_running_tool || is_tool_doing_hint(doing) {
        TypingState::Tooling
    } else {
        TypingState::Thinking
    }
}

/// Sanitizes a raw `doing` or step label for safe emission as a typing `hint`:
/// - strips control characters and collapses whitespace,
/// - masks secret-like tokens via [`mask_secrets`],
/// - collapses raw command invocations (`Running: ...`) to `"Running command"`,
/// - trims trailing ellipses/whitespace and truncates to [`MAX_TYPING_HINT_CHARS`] chars.
#[must_use]
pub fn sanitize_typing_hint(raw: Option<&str>) -> Option<String> {
    let collapsed = raw?
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let masked = mask_secrets(&collapsed, &[], None);
    let lower = masked.to_ascii_lowercase();
    let cleaned = if lower.starts_with("running:") || lower.starts_with("running ") {
        if looks_like_shell_args(&masked) {
            "Running command".to_owned()
        } else {
            masked
        }
    } else if looks_like_shell_args(&masked) {
        // Drop raw flag/argument tails while preserving the leading verb phrase if short.
        let head = masked
            .split(" -")
            .next()
            .unwrap_or(masked.as_str())
            .split(": ")
            .next()
            .unwrap_or(masked.as_str())
            .trim();
        if head.is_empty() || head.contains('/') || head.contains('=') {
            "Running command".to_owned()
        } else {
            head.to_owned()
        }
    } else {
        masked
    };
    let trimmed = cleaned.trim().trim_end_matches('…').trim();
    if trimmed.is_empty() {
        return None;
    }
    let scrubbed = collapse_filename_hint(trimmed);
    let mut out: String = scrubbed.chars().take(MAX_TYPING_HINT_CHARS).collect();
    if scrubbed.chars().count() > MAX_TYPING_HINT_CHARS {
        let len = out.trim_end().len();
        out.truncate(len);
    }
    (!out.is_empty()).then_some(out)
}

/// Sanitizes a single plan step title into a calm, plain human-readable thinking label.
/// Returns `None` for raw JSON, tool names, command prefixes, filesystem paths, or filenames.
#[must_use]
pub fn sanitize_thinking_step_label(raw: &str) -> Option<String> {
    let collapsed = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let masked = mask_secrets(&collapsed, &[], None);
    let trimmed = masked
        .trim()
        .trim_end_matches('…')
        .trim_end_matches("...")
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || trimmed.contains("\": ")
        || trimmed.contains("\":\"")
        || lower.starts_with("running:")
        || lower.starts_with("command:")
    {
        return None;
    }
    // Single snake_case token (e.g. `fact_set`, `read_file`) is a tool name, not human prose.
    if !trimmed.contains(char::is_whitespace) && trimmed.contains('_') {
        return None;
    }
    if trimmed.split_whitespace().any(is_leaky_step_token) {
        return None;
    }
    let mut out: String = trimmed.chars().take(MAX_THINKING_STEP_CHARS).collect();
    if trimmed.chars().count() > MAX_THINKING_STEP_CHARS {
        let len = out.trim_end().len();
        out.truncate(len);
    }
    (!out.is_empty()).then_some(out)
}

/// Converts persisted task/thread plan steps strictly into calm [`ThinkingStepFrame`] entries.
#[must_use]
pub fn thinking_steps_from_task_plan(steps: &[crate::task::plan::Step]) -> Vec<ThinkingStepFrame> {
    let mut out = Vec::new();
    for step in steps {
        let state = match step.state {
            crate::task::plan::StepState::Skipped => continue,
            crate::task::plan::StepState::Done => ThinkingStepPhase::Done,
            crate::task::plan::StepState::Doing => ThinkingStepPhase::Doing,
            crate::task::plan::StepState::Todo | crate::task::plan::StepState::Blocked => {
                ThinkingStepPhase::Todo
            }
        };
        let Some(label) = sanitize_thinking_step_label(&step.title) else {
            continue;
        };
        out.push(ThinkingStepFrame {
            id: step.id.to_string(),
            label,
            state,
        });
        if out.len() >= MAX_THINKING_STEPS {
            break;
        }
    }
    out
}

/// Converts live plan checklist tuples `(id, title, active_label, status)` strictly into calm
/// [`ThinkingStepFrame`] entries.
#[must_use]
pub fn thinking_steps_from_live_plan(
    entries: &[(&str, &str, Option<&str>, &str)],
) -> Vec<ThinkingStepFrame> {
    let mut out = Vec::new();
    for &(id, title, active_label, status_raw) in entries {
        let state = match status_raw.trim().to_ascii_lowercase().as_str() {
            "done" | "completed" => ThinkingStepPhase::Done,
            "in_progress" | "doing" | "running" => ThinkingStepPhase::Doing,
            "pending" | "todo" | "blocked" => ThinkingStepPhase::Todo,
            _ => continue,
        };
        let preferred = if state == ThinkingStepPhase::Doing {
            active_label.unwrap_or(title)
        } else {
            title
        };
        let Some(label) = sanitize_thinking_step_label(preferred) else {
            continue;
        };
        out.push(ThinkingStepFrame {
            id: id.to_owned(),
            label,
            state,
        });
        if out.len() >= MAX_THINKING_STEPS {
            break;
        }
    }
    out
}

fn strip_token_punctuation(token: &str) -> &str {
    token.trim_matches(|ch: char| {
        matches!(
            ch,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':' | '!' | '?'
        )
    })
}

fn has_raw_file_extension(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    RAW_FILE_EXTENSIONS
        .iter()
        .any(|ext| lower.len() > ext.len() && lower.ends_with(ext))
}

fn is_path_token(token: &str) -> bool {
    if token.starts_with('/')
        || token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with("~/")
    {
        return token.len() > 1;
    }
    if token.contains('/') {
        if token.matches('/').count() >= 2 {
            return true;
        }
        let last = token.rsplit('/').next().unwrap_or_default();
        return last.contains('.') || last.contains('_');
    }
    false
}

fn is_leaky_step_token(raw: &str) -> bool {
    let word = strip_token_punctuation(raw);
    if word.is_empty() {
        return false;
    }
    let lower = word.to_ascii_lowercase();
    lower.starts_with("mcp__")
        || lower.starts_with("mcp_")
        || is_path_token(word)
        || has_raw_file_extension(word)
}

fn collapse_filename_hint(text: &str) -> String {
    let mut parts = text.split_whitespace();
    let first = parts.next().unwrap_or_default();
    let has_leaky = text.split_whitespace().any(is_leaky_step_token);
    if !has_leaky {
        return text.to_owned();
    }
    match first.to_ascii_lowercase().as_str() {
        "reading" | "read" => "Reading files".to_owned(),
        "editing" | "edit" | "writing" | "write" => "Editing files".to_owned(),
        "checking" | "inspecting" | "opening" | "looking" => "Checking files".to_owned(),
        "searching" | "finding" => "Searching files".to_owned(),
        "running" => "Running command".to_owned(),
        _ => "Working".to_owned(),
    }
}

fn looks_like_shell_args(text: &str) -> bool {
    text.contains(" --")
        || text.contains(" -H ")
        || text.contains(" -X ")
        || text.contains(" -d ")
        || text.contains(" -s ")
        || text.contains("Bearer ")
        || text.contains("token=")
        || text.contains("api_key=")
        || text.contains("curl ")
        || text.contains("http://")
        || text.contains("https://")
}

/// Internal state tracked per active turn inside [`BufferedRelayTracker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferedTurnState {
    /// Agent identifier.
    pub agent_id: String,
    /// Display name of the agent.
    pub agent_name: String,
    /// Current typing phase.
    pub state: TypingState,
    /// Latest sanitized typing hint.
    pub hint: Option<String>,
    /// ISO-8601 turn start timestamp.
    pub started_at: String,
    /// Latest checklist progress, if any.
    pub plan: Option<TypingPlanProgress>,
    /// Plain human-readable step lines derived strictly from explicit plan steps.
    pub thinking_steps: Vec<ThinkingStepFrame>,
    /// Latest observed sequence id for the turn.
    pub last_seq: u64,
    /// Next monotonic millisecond timestamp at which a heartbeat frame is due.
    pub next_heartbeat_ms: u64,
    /// Optional deadline (monotonic ms) when a debounced step summary should flush.
    pub pending_step_due_ms: Option<u64>,
}

impl BufferedTurnState {
    fn to_frame(&self, turn: u64, seq: u64, state: TypingState) -> TypingFrame {
        TypingFrame {
            turn,
            seq,
            agent_id: self.agent_id.clone(),
            agent_name: self.agent_name.clone(),
            state,
            hint: if state == TypingState::Idle {
                None
            } else {
                self.hint.clone()
            },
            started_at: self.started_at.clone(),
            plan: if state == TypingState::Idle {
                None
            } else {
                self.plan
            },
            thinking_steps: if state == TypingState::Idle {
                Vec::new()
            } else {
                self.thinking_steps.clone()
            },
        }
    }
}

/// Pure tracker coordinating `event: typing` transitions, 4s heartbeats, and 500ms step debounce
/// deadlines across all active turns (own turn plus multi-agent lanes) in a room stream.
#[derive(Clone, Debug, Default)]
pub struct BufferedRelayTracker {
    turns: BTreeMap<u64, BufferedTurnState>,
    default_agent_id: String,
    default_agent_name: String,
}

/// Input used when seeding or registering an active turn on connect, snapshot, or lag recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedTurn<'a> {
    /// Server turn id.
    pub turn: u64,
    /// Snapshot sequence id.
    pub seq: u64,
    /// Optional agent identifier.
    pub agent_id: Option<&'a str>,
    /// Optional agent display name.
    pub agent_name: Option<&'a str>,
    /// Optional ISO-8601 start timestamp (falls back to empty string if absent).
    pub started_at: Option<&'a str>,
    /// Optional `doing` status line.
    pub doing: Option<&'a str>,
    /// Whether the turn already has buffered reply text.
    pub has_text: bool,
    /// Whether any tool step or subagent is currently running.
    pub has_running_tool: bool,
    /// Optional checklist progress `(done, total)`.
    pub plan: Option<TypingPlanProgress>,
    /// Plain human-readable step lines derived strictly from explicit plan steps.
    pub thinking_steps: Vec<ThinkingStepFrame>,
}

impl BufferedRelayTracker {
    /// Creates a new tracker with default agent attribution used when frames omit it.
    #[must_use]
    pub fn new(default_agent_id: impl Into<String>, default_agent_name: impl Into<String>) -> Self {
        Self {
            turns: BTreeMap::new(),
            default_agent_id: default_agent_id.into(),
            default_agent_name: default_agent_name.into(),
        }
    }

    fn resolve_agent(&self, agent_id: Option<&str>, agent_name: Option<&str>) -> (String, String) {
        let id = agent_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| self.default_agent_id.clone(), str::to_owned);
        let name = agent_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || {
                    if id == self.default_agent_id {
                        self.default_agent_name.clone()
                    } else {
                        id.clone()
                    }
                },
                str::to_owned,
            );
        (id, name)
    }

    /// Replaces the tracked active turn set from a fresh snapshot and returns an immediate
    /// [`TypingFrame`] for every active turn.
    pub fn sync_snapshot(
        &mut self,
        seeds: &[SeedTurn<'_>],
        fallback_started_at: &str,
        now_ms: u64,
    ) -> Vec<TypingFrame> {
        let mut next = BTreeMap::new();
        let mut frames = Vec::with_capacity(seeds.len());
        for seed in seeds {
            let (agent_id, agent_name) = self.resolve_agent(seed.agent_id, seed.agent_name);
            let state = derive_typing_state(seed.has_text, seed.has_running_tool, seed.doing);
            let hint = sanitize_typing_hint(seed.doing);
            let started_at = seed
                .started_at
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    self.turns
                        .get(&seed.turn)
                        .map(|prev| prev.started_at.clone())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_else(|| fallback_started_at.to_owned());
            let entry = BufferedTurnState {
                agent_id,
                agent_name,
                state,
                hint,
                started_at,
                plan: seed.plan,
                thinking_steps: seed.thinking_steps.clone(),
                last_seq: seed.seq,
                next_heartbeat_ms: now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS),
                pending_step_due_ms: None,
            };
            frames.push(entry.to_frame(seed.turn, seed.seq, entry.state));
            next.insert(seed.turn, entry);
        }
        self.turns = next;
        frames
    }

    /// Ensures a turn entry exists when an event arrives before a snapshot for that turn.
    fn ensure_turn(
        &mut self,
        turn: u64,
        seq: u64,
        agent_id: Option<&str>,
        agent_name: Option<&str>,
        started_at: &str,
        now_ms: u64,
    ) -> (&mut BufferedTurnState, bool) {
        let is_new = !self.turns.contains_key(&turn);
        let (resolved_id, resolved_name) = self.resolve_agent(agent_id, agent_name);
        let entry = self.turns.entry(turn).or_insert_with(|| BufferedTurnState {
            agent_id: resolved_id,
            agent_name: resolved_name,
            state: TypingState::Thinking,
            hint: None,
            started_at: started_at.to_owned(),
            plan: None,
            thinking_steps: Vec::new(),
            last_seq: seq,
            next_heartbeat_ms: now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS),
            pending_step_due_ms: None,
        });
        entry.last_seq = entry.last_seq.max(seq);
        if let Some(id) = agent_id.map(str::trim).filter(|s| !s.is_empty()) {
            id.clone_into(&mut entry.agent_id);
        }
        if let Some(name) = agent_name.map(str::trim).filter(|s| !s.is_empty()) {
            name.clone_into(&mut entry.agent_name);
        }
        if entry.started_at.is_empty() && !started_at.is_empty() {
            started_at.clone_into(&mut entry.started_at);
        }
        (entry, is_new)
    }

    /// Records a suppressed text delta, transitioning the turn to [`TypingState::Composing`].
    /// Returns a [`TypingFrame`] immediately if the turn is new or its phase transitioned.
    pub fn on_delta(
        &mut self,
        turn: u64,
        seq: u64,
        agent_id: Option<&str>,
        agent_name: Option<&str>,
        fallback_started_at: &str,
        now_ms: u64,
    ) -> Option<TypingFrame> {
        let (entry, is_new) =
            self.ensure_turn(turn, seq, agent_id, agent_name, fallback_started_at, now_ms);
        let transitioned = is_new || entry.state != TypingState::Composing;
        entry.state = TypingState::Composing;
        if transitioned {
            entry.next_heartbeat_ms = now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS);
            Some(entry.to_frame(turn, seq, entry.state))
        } else {
            None
        }
    }

    /// Records a suppressed thinking chunk. Emits immediately only when registering a new turn.
    pub fn on_think(
        &mut self,
        turn: u64,
        seq: u64,
        agent_id: Option<&str>,
        agent_name: Option<&str>,
        fallback_started_at: &str,
        now_ms: u64,
    ) -> Option<TypingFrame> {
        let (entry, is_new) =
            self.ensure_turn(turn, seq, agent_id, agent_name, fallback_started_at, now_ms);
        if is_new {
            entry.state = TypingState::Thinking;
            entry.next_heartbeat_ms = now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS);
            Some(entry.to_frame(turn, seq, entry.state))
        } else {
            None
        }
    }

    /// Records a step update, scheduling a 500ms debounced step flush (without pushing back an
    /// already-scheduled deadline for that turn) and returning a [`TypingFrame`] immediately if
    /// the turn is new or transitioned phase.
    #[expect(
        clippy::too_many_arguments,
        reason = "pure event input matching step event wire attributes and monotonic clock"
    )]
    pub fn on_step(
        &mut self,
        turn: u64,
        seq: u64,
        agent_id: Option<&str>,
        agent_name: Option<&str>,
        doing: Option<&str>,
        has_running_tool: bool,
        fallback_started_at: &str,
        now_ms: u64,
    ) -> Option<TypingFrame> {
        let (entry, is_new) =
            self.ensure_turn(turn, seq, agent_id, agent_name, fallback_started_at, now_ms);
        if let Some(hint) = sanitize_typing_hint(doing) {
            entry.hint = Some(hint);
        }
        let next_state = if entry.state == TypingState::Composing && !has_running_tool {
            TypingState::Composing
        } else {
            derive_typing_state(false, has_running_tool, doing)
        };
        let transitioned = is_new || entry.state != next_state;
        entry.state = next_state;
        if entry.pending_step_due_ms.is_none() {
            entry.pending_step_due_ms = Some(now_ms.saturating_add(STEP_DEBOUNCE_WINDOW_MS));
        }
        if transitioned {
            entry.next_heartbeat_ms = now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS);
            Some(entry.to_frame(turn, seq, entry.state))
        } else {
            None
        }
    }

    /// Records checklist progress and plain thinking steps on an active turn without
    /// interrupting its current phase. Emits a [`TypingFrame`] immediately when the turn is new
    /// or its sanitized `thinking_steps` changed.
    #[expect(
        clippy::too_many_arguments,
        reason = "pure event input matching plan event wire attributes and monotonic clock"
    )]
    pub fn on_plan(
        &mut self,
        turn: u64,
        seq: u64,
        agent_id: Option<&str>,
        agent_name: Option<&str>,
        plan: Option<TypingPlanProgress>,
        thinking_steps: Vec<ThinkingStepFrame>,
        fallback_started_at: &str,
        now_ms: u64,
    ) -> Option<TypingFrame> {
        let (entry, is_new) =
            self.ensure_turn(turn, seq, agent_id, agent_name, fallback_started_at, now_ms);
        entry.plan = plan;
        let changed = is_new || entry.thinking_steps != thinking_steps;
        if changed {
            entry.thinking_steps = thinking_steps;
            entry.next_heartbeat_ms = now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS);
            Some(entry.to_frame(turn, seq, entry.state))
        } else {
            None
        }
    }

    /// Records a subagent telemetry update; promotes turns to [`TypingState::Tooling`] when any
    /// subagent is running.
    #[expect(
        clippy::too_many_arguments,
        reason = "pure event input matching subagent event wire attributes and monotonic clock"
    )]
    pub fn on_subagent(
        &mut self,
        turn: u64,
        seq: u64,
        agent_id: Option<&str>,
        agent_name: Option<&str>,
        any_running: bool,
        fallback_started_at: &str,
        now_ms: u64,
    ) -> Option<TypingFrame> {
        let (entry, is_new) =
            self.ensure_turn(turn, seq, agent_id, agent_name, fallback_started_at, now_ms);
        let next_state = if any_running {
            TypingState::Tooling
        } else {
            entry.state
        };
        let transitioned = is_new || entry.state != next_state;
        entry.state = next_state;
        if transitioned {
            entry.next_heartbeat_ms = now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS);
            Some(entry.to_frame(turn, seq, entry.state))
        } else {
            None
        }
    }

    /// Marks any pending debounced step for `turn` as flushed (for example right before emitting
    /// a committed `chat_message`).
    pub fn clear_pending_step(&mut self, turn: u64) -> bool {
        self.turns
            .get_mut(&turn)
            .and_then(|entry| entry.pending_step_due_ms.take())
            .is_some()
    }

    /// Returns all turn ids whose debounced step window has elapsed as of `now_ms`, clearing
    /// their pending deadlines.
    pub fn take_due_steps(&mut self, now_ms: u64) -> Vec<u64> {
        let mut due = Vec::new();
        for (&turn, entry) in &mut self.turns {
            if let Some(at) = entry.pending_step_due_ms
                && now_ms >= at
            {
                entry.pending_step_due_ms = None;
                due.push(turn);
            }
        }
        due
    }

    /// Returns periodic [`TypingFrame`] heartbeats for all active turns due at `now_ms`,
    /// advancing each emitted turn's next deadline by [`TYPING_HEARTBEAT_INTERVAL_MS`].
    pub fn take_due_heartbeats(&mut self, now_ms: u64) -> Vec<TypingFrame> {
        let mut frames = Vec::new();
        for (&turn, entry) in &mut self.turns {
            if now_ms >= entry.next_heartbeat_ms {
                entry.next_heartbeat_ms = now_ms.saturating_add(TYPING_HEARTBEAT_INTERVAL_MS);
                frames.push(entry.to_frame(turn, entry.last_seq, entry.state));
            }
        }
        frames
    }

    /// Ends `turn`, drops any pending debounced step, and emits a final [`TypingState::Idle`]
    /// frame if the turn was active.
    pub fn end_turn(&mut self, turn: u64, seq: u64) -> Option<TypingFrame> {
        let entry = self.turns.remove(&turn)?;
        Some(entry.to_frame(turn, seq.max(entry.last_seq), TypingState::Idle))
    }

    /// Earliest monotonic millisecond deadline across pending step flushes and heartbeats.
    #[must_use]
    pub fn next_deadline_ms(&self) -> Option<u64> {
        self.turns
            .values()
            .flat_map(|entry| {
                std::iter::once(entry.next_heartbeat_ms).chain(entry.pending_step_due_ms)
            })
            .min()
    }

    /// Number of currently active turns tracked.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.turns.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_live_stream_versions_and_delivery_modes() {
        assert_eq!(resolve_live_stream(None, None), None);
        assert_eq!(
            resolve_live_stream(None, Some(DeliveryMode::Streaming)),
            None
        );
        assert_eq!(
            resolve_live_stream(None, Some(DeliveryMode::Buffered)),
            Some(ResolvedLiveStream {
                version: 5,
                buffered: true
            })
        );
        assert_eq!(resolve_live_stream(Some(1), None), None);
        assert_eq!(resolve_live_stream(Some(0), None), None);
        assert_eq!(
            resolve_live_stream(Some(2), None),
            Some(ResolvedLiveStream {
                version: 2,
                buffered: false
            })
        );
        assert_eq!(
            resolve_live_stream(Some(4), None),
            Some(ResolvedLiveStream {
                version: 4,
                buffered: false
            })
        );
        assert_eq!(
            resolve_live_stream(Some(4), Some(DeliveryMode::Buffered)),
            Some(ResolvedLiveStream {
                version: 4,
                buffered: true
            })
        );
        assert_eq!(
            resolve_live_stream(Some(5), None),
            Some(ResolvedLiveStream {
                version: 5,
                buffered: true
            })
        );
        assert_eq!(
            resolve_live_stream(Some(5), Some(DeliveryMode::Streaming)),
            Some(ResolvedLiveStream {
                version: 5,
                buffered: false
            })
        );
        assert_eq!(
            resolve_live_stream(Some(7), None),
            Some(ResolvedLiveStream {
                version: 5,
                buffered: true
            })
        );
    }

    #[test]
    fn parses_delivery_modes() {
        assert_eq!(
            DeliveryMode::parse("buffered"),
            Some(DeliveryMode::Buffered)
        );
        assert_eq!(
            DeliveryMode::parse(" BUFFERED "),
            Some(DeliveryMode::Buffered)
        );
        assert_eq!(
            DeliveryMode::parse("streaming"),
            Some(DeliveryMode::Streaming)
        );
        assert_eq!(DeliveryMode::parse("unknown"), None);
    }

    #[test]
    fn sanitizes_typing_hints_and_strips_raw_args_and_secrets() {
        assert_eq!(sanitize_typing_hint(None), None);
        assert_eq!(sanitize_typing_hint(Some("   \n\t ")), None);
        assert_eq!(
            sanitize_typing_hint(Some("Checking calendar…")),
            Some("Checking calendar".to_owned())
        );
        assert_eq!(
            sanitize_typing_hint(Some("Running: cargo test --workspace -- --nocapture")),
            Some("Running command".to_owned())
        );
        let synthetic = format!("Checking {}0123456789abcdef0123456789", "sk-");
        let masked = sanitize_typing_hint(Some(&synthetic)).unwrap();
        assert!(!masked.contains("0123456789abcdef"));
        let long = "Comparing ".to_owned() + &"quotes ".repeat(20);
        let sanitized = sanitize_typing_hint(Some(&long)).unwrap();
        assert!(sanitized.chars().count() <= MAX_TYPING_HINT_CHARS);
    }

    #[test]
    fn tracks_phase_transitions_heartbeats_step_debounce_and_idle_end() {
        let mut tracker = BufferedRelayTracker::new("main", "OpenSecond");

        // Initial snapshot seeds thinking turn.
        let initial = tracker.sync_snapshot(
            &[SeedTurn {
                turn: 1,
                seq: 1,
                agent_id: None,
                agent_name: None,
                started_at: Some("2026-12-23T12:00:00Z"),
                doing: Some("Thinking…"),
                has_text: false,
                has_running_tool: false,
                plan: None,
                thinking_steps: Vec::new(),
            }],
            "2026-12-23T12:00:00Z",
            100,
        );
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].state, TypingState::Thinking);
        assert_eq!(initial[0].agent_id, "main");
        assert_eq!(initial[0].agent_name, "OpenSecond");

        // First step transitions Thinking -> Tooling and sets 500ms debounce deadline.
        let step1 = tracker
            .on_step(
                1,
                2,
                None,
                None,
                Some("Reading 2 files"),
                true,
                "2026-12-23T12:00:00Z",
                200,
            )
            .expect("phase transition emits typing");
        assert_eq!(step1.state, TypingState::Tooling);
        assert_eq!(step1.hint.as_deref(), Some("Reading 2 files"));

        // Second rapid step within 500ms does NOT emit typing and does NOT push deadline past 700ms.
        assert!(
            tracker
                .on_step(
                    1,
                    3,
                    None,
                    None,
                    Some("Checking calendar"),
                    true,
                    "2026-12-23T12:00:00Z",
                    400,
                )
                .is_none()
        );
        assert_eq!(tracker.take_due_steps(699), Vec::<u64>::new());
        assert_eq!(tracker.take_due_steps(700), vec![1]);

        // Plan attaches progress for subsequent typing frames; unchanged empty thinking_steps stays quiet.
        assert!(
            tracker
                .on_plan(
                    1,
                    4,
                    None,
                    None,
                    Some(TypingPlanProgress { done: 2, total: 4 }),
                    Vec::new(),
                    "2026-12-23T12:00:00Z",
                    800,
                )
                .is_none()
        );

        // First delta transitions Tooling -> Composing immediately.
        let composing = tracker
            .on_delta(1, 5, None, None, "2026-12-23T12:00:00Z", 900)
            .expect("delta phase transition emits typing");
        assert_eq!(composing.state, TypingState::Composing);
        assert_eq!(
            composing.plan,
            Some(TypingPlanProgress { done: 2, total: 4 })
        );

        // Subsequent deltas do not emit extra typing frames.
        assert!(
            tracker
                .on_delta(1, 6, None, None, "2026-12-23T12:00:00Z", 1_000)
                .is_none()
        );

        // Heartbeat fires 4s after last transition (900 + 4000 = 4900ms).
        assert_eq!(tracker.take_due_heartbeats(4_899), Vec::new());
        let beat = tracker.take_due_heartbeats(4_900);
        assert_eq!(beat.len(), 1);
        assert_eq!(beat[0].state, TypingState::Composing);
        assert_eq!(beat[0].hint.as_deref(), Some("Checking calendar"));

        // Ending the turn emits final Idle frame and clears state.
        let idle = tracker.end_turn(1, 10).expect("end emits idle");
        assert_eq!(idle.state, TypingState::Idle);
        assert_eq!(idle.hint, None);
        assert_eq!(idle.plan, None);
        assert_eq!(tracker.active_count(), 0);
        assert!(tracker.end_turn(1, 11).is_none());
    }

    #[test]
    fn isolates_multi_agent_lanes() {
        let mut tracker = BufferedRelayTracker::new("main", "Lead");
        let _ = tracker.on_think(1, 1, Some("main"), Some("Lead"), "t1", 0);
        let lane = tracker
            .on_step(
                2,
                2,
                Some("designer"),
                Some("Designer"),
                Some("Checking layout"),
                true,
                "t2",
                100,
            )
            .expect("lane transition");
        assert_eq!(lane.turn, 2);
        assert_eq!(lane.agent_id, "designer");
        assert_eq!(lane.agent_name, "Designer");
        assert_eq!(tracker.active_count(), 2);

        let ended = tracker.end_turn(2, 3).expect("lane ends");
        assert_eq!(ended.state, TypingState::Idle);
        assert_eq!(ended.agent_id, "designer");
        assert_eq!(tracker.active_count(), 1);
    }

    #[test]
    fn composing_transitions_back_to_tooling_on_running_tool_or_subagent() {
        let mut tracker = BufferedRelayTracker::new("main", "Lead");
        let start = tracker
            .on_delta(1, 1, None, None, "2026-12-23T12:00:00Z", 100)
            .expect("first delta enters composing");
        assert_eq!(start.state, TypingState::Composing);

        // Finished tool step while composing keeps Composing.
        assert!(
            tracker
                .on_step(
                    1,
                    2,
                    None,
                    None,
                    Some("Read file"),
                    false,
                    "2026-12-23T12:00:00Z",
                    200,
                )
                .is_none()
        );

        // Running tool step after narration delta immediately transitions to Tooling with hint.
        let tooling = tracker
            .on_step(
                1,
                3,
                None,
                None,
                Some("Searching codebase"),
                true,
                "2026-12-23T12:00:00Z",
                300,
            )
            .expect("running tool transitions composing to tooling");
        assert_eq!(tooling.state, TypingState::Tooling);
        assert_eq!(tooling.hint.as_deref(), Some("Searching codebase"));

        // Final reply delta transitions Tooling -> Composing immediately.
        let composing = tracker
            .on_delta(1, 4, None, None, "2026-12-23T12:00:00Z", 400)
            .expect("reply delta transitions tooling to composing");
        assert_eq!(composing.state, TypingState::Composing);

        // Running subagent while composing also transitions to Tooling immediately.
        let sub_tooling = tracker
            .on_subagent(1, 5, None, None, true, "2026-12-23T12:00:00Z", 500)
            .expect("running subagent transitions composing to tooling");
        assert_eq!(sub_tooling.state, TypingState::Tooling);
    }

    #[test]
    fn sync_snapshot_preserves_prior_started_at_or_uses_fallback() {
        let mut tracker = BufferedRelayTracker::new("main", "Lead");
        let first = tracker.sync_snapshot(
            &[SeedTurn {
                turn: 1,
                seq: 1,
                agent_id: None,
                agent_name: None,
                started_at: None,
                doing: Some("Thinking…"),
                has_text: false,
                has_running_tool: false,
                plan: None,
                thinking_steps: Vec::new(),
            }],
            "2026-12-23T12:00:05Z",
            0,
        );
        assert_eq!(first[0].started_at, "2026-12-23T12:00:05Z");

        let refreshed = tracker.sync_snapshot(
            &[SeedTurn {
                turn: 1,
                seq: 2,
                agent_id: None,
                agent_name: None,
                started_at: None,
                doing: Some("Reading"),
                has_text: false,
                has_running_tool: true,
                plan: None,
                thinking_steps: Vec::new(),
            }],
            "2026-12-23T12:05:00Z",
            1_000,
        );
        assert_eq!(refreshed[0].started_at, "2026-12-23T12:00:05Z");
    }

    #[test]
    fn sanitizes_thinking_steps_and_blocks_raw_tools_filenames_and_json() {
        use crate::task::plan::{Step, StepState};

        let at = "2026-12-24T12:00:00Z".parse().unwrap();
        let mk = |id: u32, title: &str, state: StepState| Step {
            id,
            parent: None,
            title: title.to_owned(),
            state,
            note: None,
            link: None,
            started: None,
            finished: None,
            created: at,
            updated: at,
            blocked_reason: None,
            pre_block: None,
        };
        let steps = vec![
            mk(1, "Reviewed Q2 launch brief", StepState::Done),
            mk(2, "Reading fact_set.json", StepState::Doing),
            mk(3, "mcp__opensecond__facts", StepState::Doing),
            mk(4, r#"{"path":"secret"}"#, StepState::Todo),
            mk(5, "Comparing venue hold windows", StepState::Doing),
            mk(6, "Confirm guest access", StepState::Blocked),
            mk(7, "Skipped old draft", StepState::Skipped),
            mk(8, "fact_set", StepState::Todo),
        ];
        let frames = thinking_steps_from_task_plan(&steps);
        assert_eq!(
            frames,
            vec![
                ThinkingStepFrame {
                    id: "1".to_owned(),
                    label: "Reviewed Q2 launch brief".to_owned(),
                    state: ThinkingStepPhase::Done,
                },
                ThinkingStepFrame {
                    id: "5".to_owned(),
                    label: "Comparing venue hold windows".to_owned(),
                    state: ThinkingStepPhase::Doing,
                },
                ThinkingStepFrame {
                    id: "6".to_owned(),
                    label: "Confirm guest access".to_owned(),
                    state: ThinkingStepPhase::Todo,
                },
            ]
        );

        let live_frames = thinking_steps_from_live_plan(&[
            ("a", "Check budget", None, "completed"),
            (
                "b",
                "Compare options",
                Some("Comparing venue hold windows"),
                "in_progress",
            ),
            ("c", "Read /tmp/fact_set.json", None, "in_progress"),
            ("d", "Send summary", None, "pending"),
            ("e", "Skipped item", None, "skipped"),
        ]);
        assert_eq!(
            live_frames,
            vec![
                ThinkingStepFrame {
                    id: "a".to_owned(),
                    label: "Check budget".to_owned(),
                    state: ThinkingStepPhase::Done,
                },
                ThinkingStepFrame {
                    id: "b".to_owned(),
                    label: "Comparing venue hold windows".to_owned(),
                    state: ThinkingStepPhase::Doing,
                },
                ThinkingStepFrame {
                    id: "d".to_owned(),
                    label: "Send summary".to_owned(),
                    state: ThinkingStepPhase::Todo,
                },
            ]
        );
    }

    #[test]
    fn tracker_emits_plan_thinking_steps_and_scrubs_filename_hints() {
        // `on_step` with a raw filename never populates thinking_steps or leaks the filename in hint.
        let mut tracker = BufferedRelayTracker::new("main", "Maya");
        let frame = tracker
            .on_step(
                1,
                1,
                None,
                None,
                Some("Reading fact_set.json"),
                true,
                "2026-12-24T12:00:00Z",
                100,
            )
            .expect("step transitions to tooling");
        assert_eq!(frame.thinking_steps, Vec::new());
        assert_eq!(frame.hint.as_deref(), Some("Reading files"));

        // `on_plan` immediately emits sanitized thinking_steps.
        let plan_frame = tracker
            .on_plan(
                1,
                2,
                None,
                None,
                Some(TypingPlanProgress { done: 1, total: 2 }),
                vec![ThinkingStepFrame {
                    id: "1".to_owned(),
                    label: "Reviewed launch brief".to_owned(),
                    state: ThinkingStepPhase::Done,
                }],
                "2026-12-24T12:00:00Z",
                200,
            )
            .expect("plan change emits immediate typing frame");
        assert_eq!(plan_frame.thinking_steps.len(), 1);
        assert_eq!(plan_frame.thinking_steps[0].label, "Reviewed launch brief");
    }
}
