import type { Day, Instant } from "./common.ts";
import type { MessageBlock } from "./onboarding.ts";
import type { RoomTarget } from "./runtime.ts";
import type { TaskArtifact } from "./tasks.ts";

export interface ChatFile {
  name: string;
  url: string;
  kind: "image" | "video" | "file";
  path?: string;
}

export type LinkKind = "depends_on" | "informs" | "relates_to";
export type LinkDirection = "outgoing" | "incoming" | "mutual";
export type RollupTrigger = "done" | "blocked" | "ask" | "plan_step";

export interface RollupMeta {
  room: number;
  task: number;
  key: string;
  title: string;
  trigger: RollupTrigger;
}

import type { AttentionSurface, CanonicalThreadGroup } from "./sessions.ts";
import type { ExecutionActivity, ThreadStatus } from "./threads.ts";

export interface AnchorThread {
  room: number;
  task: number;
  key: string;
  title: string;
  status: "todo" | "working" | "waiting" | "done" | "canceled";
  live?: string | null;
  planDone?: number | null;
  planTotal?: number | null;
  replies: number;
  unread?: number;
  lastAt?: Instant | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  statusSummary?: string | null;
  threadStatus?: ThreadStatus | null;
  executionActivity?: ExecutionActivity | null;
}

export interface ThreadMeta {
  room: number;
  parent: number;
  parentName: string;
  task: number;
  anchor?: number | null;
  anchorPreview?: string | null;
  running?: boolean;
}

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

export interface QuoteInput {
  messageId: number;
  /** Optional exact excerpt from the referenced message (trimmed; at most 1000 characters). */
  excerpt?: string;
  /** Optional comment on this quote in particular (trimmed; at most 4000 characters). */
  comment?: string;
}

export interface TouchedFile {
  path: string;
  edited?: boolean;
  added?: number;
  removed?: number;
}

export interface StepDetail {
  files?: TouchedFile[];
  command?: string | null;
  exit?: number | null;
  output?: string | null;
  diff?: string | null;
  cut?: boolean;
}

export interface TraceSummary {
  steps: number;
  files: number;
  added: number;
  removed: number;
  commands: number;
}

/** A task the assistant proposed under an answer: a card the person starts or sets aside. */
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

export interface ChatMsg {
  id: number;
  mine: boolean;
  event?: boolean | null;
  text: string;
  time: string;
  at?: Instant | null;
  files?: ChatFile[] | null;
  reply?: ChatQuote | null;
  quotes?: ChatQuote[] | null;
  refs?: MessageRef[] | null;
  trace?: TraceSummary | null;
  threads?: AnchorThread[] | null;
  rollup?: RollupMeta | null;
  /** Whether this message is pinned in its room. */
  pinned?: boolean | null;
  /** Interactive X reply option cards attached to this message. */
  xReplies?: TaskArtifact[] | null;
  /** Tasks the assistant proposed with this answer. */
  proposals?: TaskProposal[] | null;
  /** Originating Agent principal id for multi-agent attribution. */
  authorAgentId?: string | null;
  /** One-tap answers offered with this answer; shown only while it is the room's latest message. */
  suggestedReplies?: SuggestedReply[] | null;
  /** Structured interactive cards attached to this message. */
  blocks?: MessageBlock[] | null;
}

/** A one-tap answer under the assistant's reply: tapping it sends `message ?? label`. */
export interface SuggestedReply {
  label: string;
  message?: string | null;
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
  files?: TouchedFile[];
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

export interface LiveStep {
  id: string;
  kind: string;
  label: string;
  status: string;
  detail?: StepDetail | null;
}

export interface MessageTrace {
  message: number;
  summary: TraceSummary;
  steps: LiveStep[];
  cut?: boolean;
  session?: string | null;
}

/** Latest known conversation context window usage for a room (`State.roomContext` and `Live.context`). */
export interface RoomContextUsage {
  usedTokens: number;
  maxTokens: number;
  percent: number;
  inputTokens?: number | null;
  cacheReadTokens?: number | null;
  cacheWriteTokens?: number | null;
  model?: string | null;
  estimated: boolean;
  compactedAt?: string | null;
  updatedAt: string;
}

/** Live SSE payload emitted on `event: room_context` when a room's context window usage updates or clears. */
export interface RoomContextEvent {
  room: number;
  context?: RoomContextUsage | null;
}

export interface Live {
  text: string;
  doing: string | null;
  steps?: LiveStep[];
  thinking?: string | null;
  thinkingHeading?: string | null;
  plan?: LivePlanItem[];
  groups?: LiveActivityGroup[];
  subagents?: LiveSubagent[];
  startedAt?: string | null;
  turn?: number | null;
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

/** What sending a message does while a room is already busy. */
export type BusySendMode = "queue" | "interrupt";

/** A user message queued behind the room's running turn: not in the chat until its turn starts. */
export interface QueuedMessage {
  /** The queued message's own id (its chat message gets another when its turn starts). */
  id: number;
  /** One-line preview for the tray. */
  text: string;
  /** The whole text, for editing it (left out by older servers). */
  fullText?: string;
  at: Instant;
}

/** Target queued message in a room for `queueCancel` / `queueRunNow`. */
export interface QueueTarget {
  room: number;
  message: number;
}

/** `queueEdit`: a queued message's new text (its quotes and files stay). */
export interface QueueEdit extends QueueTarget {
  text: string;
}

/** `event: queue`: the room's queued messages, whole, after any change. */
export interface LiveQueueEvent {
  queued: QueuedMessage[];
}

export interface TalkRequest {
  text: string;
  files: ChatFile[];
  room: number;
  replyTo?: number;
  /** Exact excerpt quoted from the replied-to message (trimmed; at most 1000 characters). */
  replyQuote?: string;
  /** Ordered quotes attached to this message (max 8). */
  quotes?: QuoteInput[];
  /** Optional per-message override for how sending in a busy room behaves. */
  mode?: BusySendMode;
}

export interface TalkResult {
  ok: boolean;
  started: boolean;
  id?: number;
  /** Set when the message waits in the room's queue (its queued id): not in the chat until its turn starts. */
  queued?: number;
}

export interface ThreadSteerRequest {
  text: string;
  files: ChatFile[];
  replyTo?: number;
  replyQuote?: string;
  quotes?: QuoteInput[];
}

export interface ThreadSteerReply {
  ok: boolean;
  room: number;
  task: number;
  message: number;
  to: "assistant" | "worker" | "session";
  session?: string | null;
  queued?: boolean;
}

export interface BranchTaskRequest {
  title?: string;
  brief?: string;
  model?: string;
  target?: RoomTarget;
  start?: boolean;
}

export interface BranchTaskReply {
  ok: boolean;
  task: number;
  key: string;
  room: number;
  parent: number;
  anchor: number;
  thread: AnchorThread;
}

export interface TrackSessionRequest {
  room?: number;
  title?: string;
}

export interface TrackSessionReply {
  ok: boolean;
  task: number;
  key: string;
  room: number;
  parent: number;
  anchor: number;
  session: string;
  thread: AnchorThread;
}

export interface NodeCard {
  room: number;
  summary: string;
  updatedAt: Instant;
}

export interface NodeCardResponse {
  room: number;
  card?: NodeCard | null;
}

export interface SetNodeCardRequest {
  summary: string;
}

export interface NodeLink {
  id: number;
  from: number;
  to: number;
  peer: number;
  peerName: string;
  peerTask?: number | null;
  kind: LinkKind;
  direction: LinkDirection;
  note?: string | null;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface NodeLinksResponse {
  room: number;
  links: NodeLink[];
}

export interface SetNodeLinkRequest {
  to: number;
  kind: LinkKind;
  note?: string | null;
}

export interface SetNodeLinkReply {
  ok: boolean;
  link: NodeLink;
}

export interface DropNodeLinkReply {
  ok: boolean;
}

export type TodoDue = Day | null;
