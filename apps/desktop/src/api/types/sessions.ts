import type { ExecutionActivity, ThreadStatus } from "./threads.ts";
import type { ChatFile } from "./chat.ts";
import type { Instant } from "./common.ts";

export type RunnerMachine = string;
/** A model's reasoning choice (its `effort` option's value), as the picker lists it. */
export type Effort = string;

export interface RunnerSession {
  id: string;
  machine: RunnerMachine;
  place: string;
  title: string;
  project: string;
  status: string;
  updatedAt: Instant;
  doing: string | null;
  account: string | null;
  accountName: string | null;
  cwd: string | null;
  branch: string | null;
  ask: string | null;
  last: string | null;
  statusLine: string | null;
  since: Instant | null;
  direct: boolean;
  model: string | null;
  effort: string | null;
  question: string | null;
  tasks: number[];
  room: number;
  /** The task thread room linked to it, when it has one. */
  threadRoom?: number | null;
}

export interface ExternalThread {
  id: string;
  machine: string;
  title: string;
  project: string;
  status: string;
  updatedAt: Instant;
  ask: string | null;
  last: string | null;
  statusLine: string | null;
  tasks: number[];
}

export interface ExternalThreadActivity {
  title: string | null;
  status: string;
  updatedAt: Instant | null;
  items: { type: string; title?: string | null; text: string; at?: Instant | null }[];
}

export type SuperviseWorkState =
  "pending" | "leased" | "working" | "waiting_child" | "escalated" | "done" | "failed" | "canceled" | (string & {});

export type CanonicalThreadGroup = "working" | "waiting" | "idle" | "resolved" | (string & {});

export type CanonicalThreadState = "running" | "waiting" | "ready" | "done" | "failed" | (string & {});

export type AttentionSurface = "needs_you" | "home_direct" | "team_drawer" | (string & {});

/** One piece of work going on, waiting on you, or just finished (state.executions, ADR 0044). */
export interface Execution {
  /** `task:<id>`, or `session:<id>` for a session no listed task covers. */
  id: string;
  /** `guarded` (a worker), `coding` (a session the assistant opened), `direct` (your own). */
  policy: string;
  /** `running`, `queued`, `waiting` or `finished`. */
  state: string;
  task?: number | null;
  key?: string | null;
  session?: string | null;
  /** The room it belongs to (never a thread room). */
  room: number;
  title: string;
  step?: string | null;
  machine?: string | null;
  place?: string | null;
  planDone?: number | null;
  planTotal?: number | null;
  since?: Instant | null;
  updated: Instant;
  /** Canonical supervision work-contract state. Absent on older servers. */
  workState?: SuperviseWorkState | null;
  /** Canonical room-threads group. Absent on older servers. */
  threadGroup?: CanonicalThreadGroup | null;
  /** Canonical task-thread badge state. Absent on older servers. */
  threadState?: CanonicalThreadState | null;
  /** Canonical attention surface. Absent on older servers. */
  surface?: AttentionSurface | null;
  /** Branch lead hosting the team drawer when tucked. Absent on older servers. */
  drawerLead?: string | null;
  /** Canonical short status badge label. Absent on older servers. */
  statusLabel?: string | null;
  /** Canonical single-line status summary. Absent on older servers. */
  statusSummary?: string | null;
  /** Canonical bounded Thread room id backing this execution. Absent on older servers. */
  threadId?: number | null;
  /** Canonical Thread lifecycle status. Absent on older servers. */
  threadStatus?: ThreadStatus | null;
  /** Canonical live execution activity indicator. Absent on older servers. */
  executionActivity?: ExecutionActivity | null;
}

export interface AgentNow {
  id: string;
  task: number;
  key: string;
  title: string | null;
  name: string | null;
  line: string | null;
  started: Instant | null;
  tokens: number | null;
  viewer: string | null;
  parent: string | null;
  lead: boolean;
  kind?: string | null;
  machine?: string | null;
  place?: string | null;
  account?: string | null;
  accountName?: string | null;
}

export interface TodoItem {
  id?: string;
  content: string;
  status: "pending" | "in_progress" | "completed";
  activeForm?: string;
}

export interface LiveAgent {
  id: string;
  description?: string;
  tokens?: number;
  tools?: number;
  last?: string | null;
  running?: boolean;
  started?: Instant;
}

export interface SessionQuestion {
  question: string;
  header?: string | null;
  multiSelect?: boolean;
  options: { label: string; description?: string | null }[];
}

export interface SessionStep {
  seq: number;
  turn: string | null;
  at: Instant | null;
  kind: string;
  text?: string;
  by?: string;
  name?: string;
  summary?: string;
  doing?: string;
  input?: string;
  error?: boolean;
  outcome?: string;
  n?: number;
  parent?: string;
  id?: string;
  diff?: string;
  files?: Omit<ChatFile, "path">[];
  questions?: SessionQuestion[];
  ms?: number;
  lines?: number;
  todos?: TodoItem[];
}

export interface SessionHead {
  id: string;
  title: string;
  status: string;
  running?: boolean;
  cwd?: string | null;
  project?: string | null;
  account?: string | null;
  accountName?: string | null;
  branch?: string | null;
  worktree?: string | null;
  meta?: { direct?: boolean } | null;
  model?: string | null;
  effort?: string | null;
  created?: Instant;
  updated?: Instant;
  place?: string;
  tasks?: number[];
  doing?: string | null;
  since?: Instant | null;
  turn?: string | null;
  tokens?: number | null;
  agents?: LiveAgent[];
  queued?: number;
  threadRoom?: number | null;
}

export interface SessionTranscript {
  session: SessionHead;
  events: SessionStep[];
  earlier?: boolean;
}

export type SessionLiveEvent =
  | { type: "head"; session: SessionHead }
  | { type: "step"; step: SessionStep }
  | { type: "delta"; turn: string; text: string; start?: true }
  | { type: "think"; turn: string; text: string; start?: true; since?: Instant }
  | { type: "tokens"; turn: string; tokens: number };

export interface NewSessionRequest {
  machine: RunnerMachine;
  cwd: string;
  text: string;
  model?: string;
  effort?: Effort;
  files: ChatFile[];
  account?: string;
  worktree?: { branch?: string };
  title?: string;
}

export interface NewSessionResult {
  ok: boolean;
  id: string;
  turn: string;
  session: SessionHead;
}

export interface SessionMoved {
  ok: boolean;
  task: number;
}

export interface SessionSendResult {
  ok: boolean;
  turn?: string;
  queued?: boolean | number;
  to?: string;
  session?: string;
}

export interface SessionSettings {
  model?: string;
  effort?: Effort | null;
  title?: string;
}

export interface FolderEntry {
  path: string;
  name: string;
  git: boolean;
}

export interface FolderRoots {
  machine: string;
  home: string;
  recent: (FolderEntry & { used: Instant })[];
  documents: string;
  projects: { name: string; path: string }[];
}

export interface FolderListing {
  machine: string;
  home: string;
  path: string;
  git: boolean;
  folders: FolderEntry[];
}

export interface Branches {
  repo: string;
  current: string;
  branches: string[];
}
