import type { Instant } from "./common";
import type { MessageBlock } from "./delegation";
import type { RollupMeta, RollupTrigger } from "./node";
import type { AnchorThread } from "./taskThread";
import type { StepDetail, TraceSummary } from "./trace";

/** A file stored on the server for the chat (POST /api/uploads). Sending one back needs its `path` unchanged. */
export interface ChatFile {
  name: string;
  /** A server path ("/uploads/…"), fetched with the session. */
  url: string;
  kind: "image" | "video" | "file";
  /** Where it sits on the server: the server only accepts files from its uploads folder. */
  path?: string;
}

/**
 * What an answer is about, shown as chips under it. A report or file points at /api/artifacts/<id> or an https link;
 * an HTML report is also a ChatFile ending in .html.
 */
export interface MessageRef {
  kind: "task" | "pr" | "ticket" | "card" | "report" | "file" | "thread";
  label: string;
  title?: string;
  url?: string;
  task?: number;
  name?: string;
  room?: number;
  trigger?: RollupTrigger;
}

/** The message a reply quotes. */
export interface ChatQuote {
  id: number;
  mine: boolean;
  at?: Instant | null;
  text: string;
  file?: ChatFile | null;
  /** True when `text` is a user-selected excerpt rather than an auto-truncated preview of the whole message. */
  quoted?: boolean;
  /** What the person said about this quote in particular (absent for a bare quote). */
  comment?: string | null;
}

/** One quote reference sent when attaching quotes to a message. */
export interface QuoteInput {
  messageId: number;
  /** Optional exact excerpt from the referenced message (trimmed; at most 1 000 characters). */
  excerpt?: string;
  /** Optional comment on this quote in particular (trimmed; at most 4 000 characters). */
  comment?: string;
}

export interface ChatMsg {
  /** The server's row id: stable however the list around it changes. */
  id: number;
  mine: boolean;
  /** The server's own line to OpenSecond (events, check-ins), not OpenSecond's words. */
  event?: boolean | null;
  text: string;
  /** A relative label ("now", "4m", "3h", "2d") as of when the server answered (docs/api.md); screens show `at` as a clock. */
  time: string;
  at?: Instant | null;
  files?: ChatFile[] | null;
  reply?: ChatQuote | null;
  /** Ordered list of quotes attached to this message. */
  quotes?: ChatQuote[] | null;
  refs?: MessageRef[] | null;
  /** Summary of the turn's tool/step trace; `GET /api/messages/{id}/trace` fetches the full steps. */
  trace?: TraceSummary | null;
  /** Anchored task threads branched or tracked from this message. */
  threads?: AnchorThread[] | null;
  /** Structured metadata when this message is a child thread roll-up. */
  rollup?: RollupMeta | null;
  /** Whether this message is pinned in its room. */
  pinned?: boolean | null;
  /** Tasks the assistant proposed with this answer: cards to start or set aside. */
  proposals?: TaskProposal[] | null;
  /** Originating Agent principal id for multi-agent attribution. */
  authorAgentId?: string | null;
  /** Structured interactive cards (unknown kinds are ignored safely). */
  blocks?: MessageBlock[] | null;
  /** One-tap answers offered with this answer; shown only while it is the room's latest message. */
  suggestedReplies?: SuggestedReply[] | null;
}

/** A one-tap answer under the assistant's reply: tapping it sends `message ?? label`. */
export interface SuggestedReply {
  label: string;
  message?: string | null;
}

/** A task the assistant proposed under an answer. Nothing is made until it is started. */
export interface TaskProposal {
  id: number;
  kind: "task" | "routine" | (string & {});
  title: string;
  summary: string;
  scope?: string | null;
  eta?: string | null;
  state: "proposed" | "started" | "dismissed" | (string & {});
  taskId?: number | null;
  taskKey?: string | null;
  threadRoom?: number | null;
}

/** POST /api/rooms/{id}/proposals/{proposalId}/start or /dismiss reply. */
export interface ProposalReply {
  ok: boolean;
  proposal: TaskProposal;
}

/** A pinned message summary in a room, ordered newest-pinned first. */
export interface PinnedMessage {
  id: number;
  mine: boolean;
  at: Instant;
  pinnedAt: Instant;
  text: string;
  file?: ChatFile | null;
}

/** POST/DELETE /api/messages/{id}/pin reply. */
export interface PinMessageReply {
  ok: boolean;
  room: number;
  pinned: PinnedMessage[];
}

/** GET /api/history: at most 60 messages, oldest first. */
export interface ChatPage {
  chat: ChatMsg[];
}

export type LivePlanStatus = "pending" | "in_progress" | "done" | "skipped" | "failed" | (string & {});

export interface LivePlanItem {
  id: string;
  title: string;
  status: LivePlanStatus;
  activeLabel?: string | null;
}

export type LiveGroupKind = "read" | "search" | "edit" | "run" | "subagent" | "mcp" | "web" | "system" | "tool" | (string & {});

export interface LiveActivityGroup {
  id: string;
  kind: LiveGroupKind;
  summary: string;
  status: string;
  count: number;
  stepIds?: string[];
  files?: { path: string; edited?: boolean; added?: number; removed?: number }[];
}

export type LiveSubagentStatus = "running" | "done" | "failed" | (string & {});

export interface LiveSubagent {
  id: string;
  conversationId?: string | null;
  role: string;
  model?: string | null;
  status: LiveSubagentStatus;
  currentStep?: string | null;
  toolCount?: number;
  recentSteps?: string[];
  startedAt?: string | null;
  finishedAt?: string | null;
}

/** Current conversation context window occupancy tracked for a room. */
export interface RoomContextUsage {
  usedTokens: number;
  maxTokens: number;
  /** Occupancy percentage (`0..=100`). */
  percent: number;
  inputTokens?: number | null;
  cacheReadTokens?: number | null;
  cacheWriteTokens?: number | null;
  model?: string | null;
  estimated: boolean;
  compactedAt?: Instant | null;
  updatedAt: Instant;
}

/** Named `room_context` SSE payload updating or resetting a room's context window occupancy. */
export interface RoomContextEvent {
  room: number;
  context?: RoomContextUsage | null;
}

/** One /api/live value while OpenSecond works: its current step, steps trail, and optional streaming text. */
export interface Live {
  text: string;
  doing: string | null;
  /** The turn's steps so far, oldest first (the latest 20); left out by a server that has none or doesn't send them. */
  steps?: LiveStep[];
  /** Masked live thinking summary tail while reasoning. */
  thinking?: string | null;
  /** Masked short heading for the active thinking block, when extracted. */
  thinkingHeading?: string | null;
  /** Live turn checklist (`update_steps`, ACP `plan`, or `TodoWrite`). */
  plan?: LivePlanItem[];
  /** Purposeful grouped work summaries folded from `steps`. */
  groups?: LiveActivityGroup[];
  /** Active and completed helper subagents in this turn. */
  subagents?: LiveSubagent[];
  /** ISO-8601 UTC timestamp when the active turn started. */
  startedAt?: string | null;
  /** Monotonic server turn id for correlating deltas and committed messages. */
  turn?: number | null;
  /** Latest conversation context window occupancy for this room. */
  context?: RoomContextUsage | null;
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export interface LiveSnapshot {
  seq: number;
  live: Live | null;
  /** Other Agents' live turns running beside the room's own (`?v=4`), each naming its Agent. */
  lanes?: Live[];
}

export interface LiveDelta {
  turn: number;
  seq: number;
  start?: boolean;
  text: string;
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export interface LiveThink {
  turn: number;
  seq: number;
  start?: boolean;
  text: string;
  heading?: string | null;
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export interface LiveStepEvent {
  turn: number;
  seq: number;
  doing?: string | null;
  steps?: LiveStep[];
  groups?: LiveActivityGroup[];
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export interface LivePlanEvent {
  turn: number;
  seq: number;
  source?: string | null;
  items: LivePlanItem[];
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export interface LiveSubagentEvent {
  turn: number;
  seq: number;
  subagents: LiveSubagent[];
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export interface LiveMessageEvent {
  turn?: number | null;
  message: ChatMsg;
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export type TurnEndReason = "replied" | "no_reply" | "stopped" | "failed" | "idle" | (string & {});

export interface LiveTurnEnd {
  turn: number;
  seq: number;
  reason: TurnEndReason;
  messageId?: number | null;
  /** The Agent whose turn this is (`main` for the person's assistant), when the server names it. */
  agentId?: string | null;
  /** That Agent's name, as the apps show it. */
  agentName?: string | null;
}

export type RoomStreamEvent =
  | { kind: "snapshot"; payload: LiveSnapshot }
  | { kind: "delta"; payload: LiveDelta }
  | { kind: "think"; payload: LiveThink }
  | { kind: "step"; payload: LiveStepEvent }
  | { kind: "plan"; payload: LivePlanEvent }
  | { kind: "subagent"; payload: LiveSubagentEvent }
  | { kind: "chat_message"; payload: LiveMessageEvent }
  | { kind: "turn_end"; payload: LiveTurnEnd }
  | { kind: "queue"; payload: LiveQueueEvent };

/** One step of a turn's trail: a stretch of thinking, a tool call, a helper agent or the agent's own work. */
export interface LiveStep {
  /** Unique within the turn. */
  id: string;
  /** One of `LIVE_STEP_KIND`'s words, or a newer one. */
  kind: string;
  /** What it does, one plain line. */
  label: string;
  /** One of `LIVE_STEP_STATUS`'s words, or a newer one (read as running). */
  status: string;
  /** What it did (files touched, command, exit code); diff & output are included in persisted traces. */
  detail?: StepDetail | null;
}

/** What sending a message does while a room is already busy. */
export type BusySendMode = "queue" | "interrupt";

/** A user message queued behind the room's running turn. */
export interface QueuedMessage {
  /** The queued message's own id (its chat message gets another when its turn starts). */
  id: number;
  /** One-line preview for the tray. */
  text: string;
  /** The whole text, for editing it (left out by older servers). */
  fullText?: string;
  at: Instant;
}

/** `event: queue`: the room's queued messages, whole, after any change. */
export interface LiveQueueEvent {
  queued: QueuedMessage[];
}

/** POST /api/talk. */
export interface TalkRequest {
  text: string;
  files: ChatFile[];
  room: number;
  replyTo?: number;
  /** Exact excerpt quoted from the replied-to message (trimmed; at most 1 000 characters). */
  replyQuote?: string;
  /** Ordered quotes attached to this message (max 8). */
  quotes?: QuoteInput[];
  /** Optional per-message override for how sending in a busy room behaves. */
  mode?: BusySendMode;
}

/** The answer comes in the chat; a refusal arrives as an error. */
export interface TalkResult {
  ok: boolean;
  started: boolean;
  /** Family rooms: the message's id. */
  id?: number;
  /** Set when the message waits in the room's queue (its queued id): not in the chat until its turn starts. */
  queued?: number;
}
