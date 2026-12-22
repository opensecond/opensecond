import type { ChatFile } from "./chat";
import type { Instant } from "./common";

/** A runner machine's id, as GET /api/machines lists it (`Machine.id`); its words are that machine's `name`. */
export type RunnerMachine = string;

/** A Claude Code session on OpenSecond's runner ("r-…"), or an OpenSecond worker ("w-<task>"). */
export interface RunnerSession {
  id: string;
  machine: RunnerMachine;
  /** The machine in words, as the server names it. */
  place: string;
  title: string;
  project: string;
  /** queued, running, completed, failed, interrupted, idle, waiting. */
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
  /** Only while running. */
  since: Instant | null;
  /** Your own session, opened and driven from the app. */
  direct: boolean;
  model: string | null;
  effort: string | null;
  /** A question (AskUserQuestion) waiting for you. */
  question: string | null;
  tasks: number[];
  room: number;
  /** The task thread room linked to it, when it has one. */
  threadRoom?: number | null;
}

/** A thread another coding app runs, still running, shown read-only. */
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

/** GET /api/t3/activity: an external thread's latest activity, read-only. */
export interface ExternalThreadActivity {
  title: string | null;
  status: string;
  updatedAt: Instant | null;
  items: { type: string; title?: string | null; text: string; at?: Instant | null }[];
}

/** An agent running now across your tasks (state.agentsNow). */
export type SuperviseWorkState =
  "pending" | "leased" | "working" | "waiting_child" | "escalated" | "done" | "failed" | "canceled" | (string & {});

export type CanonicalThreadGroup = "working" | "waiting" | "idle" | "resolved" | (string & {});

export type CanonicalThreadState = "running" | "waiting" | "ready" | "done" | "failed" | (string & {});

export type AttentionSurface = "needs_you" | "home_direct" | "team_drawer" | (string & {});

export type ThreadStatus = "active" | "needs_you" | "done" | "parked" | "archived" | (string & {});

export type ExecutionActivity = "idle" | "thinking" | "running_tools" | "waiting_input" | "error" | (string & {});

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
  since?: string | null;
  updated: string;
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
  /** Canonical thread room id when tracked. Absent on older servers. */
  threadId?: number | null;
  /** Canonical unified thread lifecycle status. Absent on older servers. */
  threadStatus?: ThreadStatus | null;
  /** Canonical runtime execution activity. Absent on older servers. */
  executionActivity?: ExecutionActivity | null;
}

export interface AgentNow {
  /** "lead-<task>" or "agent-<id>". */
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
  /** Who runs it (newer servers): worker, session, lead (an ultra run's), direct (your own) or helper (a sub-agent). */
  kind?: string | null;
  /** The runner machine it's on (an id of GET /api/machines); place says it in words. */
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

/** One step of a session's transcript. */
export interface SessionStep {
  seq: number;
  /** "r-xxxx:n". */
  turn: string | null;
  at: Instant | null;
  /** user, text, tool, result, end, system, question, thinking, todos. */
  kind: string;
  text?: string;
  /** opensecond, opensecond, runner, self. */
  by?: string;
  name?: string;
  summary?: string;
  doing?: string;
  input?: string;
  error?: boolean;
  outcome?: string;
  n?: number;
  /** The sub-agent call this step happened inside. */
  parent?: string;
  /** The tool call's id. */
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
  /** Live "head" events only. */
  turn?: string | null;
  tokens?: number | null;
  agents?: LiveAgent[];
  queued?: number;
  /** Task thread room backing this session, if tracked. */
  threadRoom?: number | null;
}

/** GET /api/runner/sessions/<id>/transcript. */
export interface SessionTranscript {
  session: SessionHead;
  events: SessionStep[];
  earlier?: boolean;
}

/** One data payload of /api/runner/sessions/<id>/live. Workers ("w-") only send head and step. */
export type SessionLiveEvent =
  | { type: "head"; session: SessionHead }
  | { type: "step"; step: SessionStep }
  /** Text as it streams; `start` begins a new block (replace the buffer). */
  | { type: "delta"; turn: string; text: string; start?: true }
  | { type: "think"; turn: string; text: string; start?: true; since?: Instant }
  | { type: "tokens"; turn: string; tokens: number };

/** A reasoning effort: the server lists each model's (the room's picker); a newer one may send more. */
export type Effort = "low" | "medium" | "high" | "xhigh" | "max" | (string & {});

/** POST /api/runner/sessions: one of your own sessions. */
export interface NewSessionRequest {
  machine: RunnerMachine;
  cwd: string;
  text: string;
  model?: string;
  effort?: Effort;
  files: ChatFile[];
  account?: string;
  /** A new worktree ({}), or one on an existing branch. */
  worktree?: { branch?: string };
  title?: string;
}

export interface NewSessionResult {
  ok: boolean;
  id: string;
  turn: string;
  session: SessionHead;
}

/** A session moved to another task (POST /api/runner/sessions/<id>/task): the task it works on now. */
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

/** GET /api/runner/folders without a path: where to start. */
export interface FolderRoots {
  machine: string;
  home: string;
  recent: (FolderEntry & { used: Instant })[];
  documents: string;
  projects: { name: string; path: string }[];
}

/** GET /api/runner/folders?path=: one folder's folders. */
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
