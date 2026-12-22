import type { Author, StepState } from "../wire.ts";
import type { ChatFile, ThreadMeta } from "./chat.ts";
import type { Day, Instant } from "./common.ts";
import type { ExecutionActivity, ThreadStatus } from "./threads.ts";
import type { AttentionSurface, CanonicalThreadGroup, CanonicalThreadState, RunnerSession, SuperviseWorkState } from "./sessions.ts";

export type TaskStatus = "todo" | "working" | "waiting" | "done" | "canceled";
export type NeedKind = "approve" | "choose" | "do";
export type TaskState =
  "needs_you" | "blocked" | "running" | "waiting_others" | "idle" | "not_started" | "done" | "archived" | (string & {});
export type Facet =
  | "state"
  | "project"
  | "area"
  | "owner"
  | "deadline"
  | "hard"
  | "decide"
  | "goal"
  | "hut"
  | "fresh"
  | "plan"
  | "size"
  | "priority"
  | "link"
  | (string & {});

export interface FacetPick {
  facet: Facet;
  values: string[];
}

export interface TaskFilter {
  text: string;
  facets: FacetPick[];
}

export type TaskSort = "board" | "deadline" | "updated" | "priority" | "project" | (string & {});

export interface TaskQueryRequest {
  filter: TaskFilter;
  sort?: TaskSort | null;
  limit?: number;
}

export interface FacetValue {
  value: string;
  label: string;
  count: number;
}

export interface FacetCounts {
  facet: Facet;
  label: string;
  values: FacetValue[];
}

export interface TaskQueryAnswer {
  tasks: Issue[];
  total: number;
  facets: FacetCounts[];
}

export interface NeedsCount {
  total: number;
  tasks: number;
  subtasks?: number | null;
  sessions: number;
  approvals: number;
  later: number;
}

export type ParseSource = "model" | "keywords" | (string & {});

export interface ParsedChip {
  facet: Facet;
  values: string[];
  label: string;
  from: string;
}

export interface ParsedFilter {
  filter: TaskFilter;
  chips: ParsedChip[];
  rest: string;
  source: ParseSource;
  unsure?: string[] | null;
}

export interface TaskView {
  id: string;
  name: string;
  builtin: boolean;
  pinned: boolean;
  position: number;
  filter: TaskFilter;
  sort?: TaskSort | null;
  count: number;
  updated?: Instant | null;
}

export interface TaskViews {
  views: TaskView[];
}

export interface NewTaskView {
  name: string;
  filter: TaskFilter;
  sort?: TaskSort | null;
  pinned: boolean;
}

export interface TaskViewPatch {
  name?: string;
  filter?: TaskFilter;
  sort?: TaskSort | null;
  pinned?: boolean;
  position?: number;
}

export type TaskIdleCode =
  | "no_brief"
  | "no_agent"
  | "provider_not_ready"
  | "slots_busy"
  | "hut_offline"
  | "agent_disabled"
  | "parked"
  | "ready_to_start"
  | (string & {});

export interface TaskIdle {
  code: TaskIdleCode;
  message: string;
}

export interface TaskLiveEvent {
  taskId: number;
  status: TaskStatus;
  state: string;
  doing?: string | null;
  idle?: TaskIdle | null;
  planStep?: string | null;
  updatedAt: Instant;
  workState?: SuperviseWorkState | null;
  threadState?: CanonicalThreadState | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  statusLabel?: string | null;
  statusSummary?: string | null;
}

export interface TaskLive {
  state: string;
  since?: Instant | null;
  alarm: boolean;
  inferred?: boolean | null;
  run?: {
    machine: string;
    place?: string | null;
    thread: string;
    title?: string | null;
    worker: boolean;
    requested?: Instant | null;
    started?: Instant | null;
    session?: string | null;
  } | null;
  runner?: string | null;
  until?: Instant | null;
  by?: number | null;
  last?: { ended?: Instant | null; line?: string | null } | null;
  watch?: { id: number; title?: string | null; nextAt: Instant; every: number; note?: string | null; noteAt?: Instant | null } | null;
  checkin?: { at: Instant; why: string } | null;
  checking?: boolean | null;
  waitingOn?: string | null;
  blocked?: boolean | null;
  doing?: string | null;
  idle?: TaskIdle | null;
  workState?: SuperviseWorkState | null;
  threadState?: CanonicalThreadState | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  statusLabel?: string | null;
  statusSummary?: string | null;
  threadStatus?: ThreadStatus | null;
  executionActivity?: ExecutionActivity | null;
}

export interface DecisionChoice {
  label: string;
  title?: string | null;
  summary?: string | null;
  fields?: { k: string; v: string }[] | null;
  badge?: string | null;
  why?: string | null;
  then?: string | null;
  more?: string | null;
  media?: number[] | null;
}

export interface Decision {
  question: string;
  options: string[];
  draft?: string | null;
  kind?: NeedKind | null;
  brief?: string[] | null;
  notes?: string[] | null;
  recommend?: number | null;
  asked?: Instant | null;
  checked?: Instant | null;
  context?: string | null;
  choices?: DecisionChoice[] | null;
}

export interface XReplyOption {
  text: string;
  why: string | null;
  label?: string;
  style?: string;
  intent_url?: string;
}

export interface XReply {
  post_url: string;
  post_id: string;
  author: string | null;
  author_name: string | null;
  followers?: number;
  posted_at: Instant | null;
  post_text: string | null;
  metrics?: { likes?: number; replies?: number; reposts?: number; views?: number };
  replies: XReplyOption[];
  check: string | null;
  room?: {
    winners_pattern: string | null;
    top_replies: { author: string; text: string; likes: number | null; url: string | null }[];
  };
  posted?: { option: number; text: string; at: Instant };
}

export interface TaskArtifact {
  id: number;
  kind: string;
  name: string;
  caption?: string | null;
  url: string;
  thumb?: string | null;
  at: Instant;
  x?: XReply | null;
  /** The result round it came in, from 1 (each batch of pictures and videos is the next one); none before rounds. */
  round?: number | null;
  /** A short name for its round. */
  roundLabel?: string | null;
  /** Its place in its round, from 0, in the order the work gave them. */
  position?: number | null;
}

export interface TaskRollup {
  done: number;
  total: number;
  waiting: number[];
  progress?: number | null;
  of?: number | null;
  left?: number | null;
  unit?: string | null;
}

export interface TaskLink {
  kind: string;
  ref: string;
  machine?: string | null;
  title?: string | null;
  status?: string | null;
  at?: Instant | null;
  line?: string | null;
}

/** Where a history line shows: `trace` and `ask` in Activity & logs, `checkpoint` and `message` in the conversation. */
export type MomentKind = "trace" | "checkpoint" | "message" | "ask";

export interface TaskMoment {
  at: Instant;
  who: string;
  text: string;
  /** None from an older server, or for a line written before kinds. */
  kind?: MomentKind | (string & {}) | null;
  /** The result round the line published. */
  round?: number | null;
}

export interface RunInfo {
  id: number;
  kind: string;
  machine: string;
  thread: string;
  title: string | null;
  asked: string | null;
  answer: string | null;
  status: string | null;
  requested: Instant | null;
  started: Instant | null;
  ended: Instant | null;
  outcome: string | null;
  account?: string | null;
  live?: boolean;
  session?: string | null;
  imported?: boolean;
}

export interface AgentsLine {
  done: number;
  total: number;
  running: number;
}

export interface UltraAgent {
  id: number;
  name: string | null;
  kind: "part" | "verify" | "lane" | "other" | null;
  part: number | null;
  state: string | null;
  last: string | null;
  tokens: number | null;
  tools: number | null;
  account: string | null;
  accountName: string | null;
  machine: string | null;
  run: string;
  started: Instant | null;
  ended: Instant | null;
  workflow: boolean;
  viewer: string | null;
  parent: string | null;
}

export interface UltraLead {
  viewer: string;
  name: string;
  place: string;
  state: string;
  running: boolean;
  doing: string | null;
  started: Instant | null;
  ended: Instant | null;
  tokens: number | null;
  cost: number | null;
}

export interface UltraRun {
  on: boolean;
  state: "planning" | "asking" | "running" | "capped" | null;
  parallel: number;
  budget: number;
  spent: number;
  cost: number | null;
  leadTokens: number | null;
  account: string | null;
  plan: { parts: unknown[]; agents: number; tokens: number; accounts: string[]; note: string | null } | null;
  done: number;
  total: number;
  running: number;
  agents: UltraAgent[];
  lead: UltraLead | null;
}

export interface PlanStep {
  id: number;
  parent?: number | null;
  title: string;
  state: StepState | (string & {});
  note?: string | null;
  link?: string | null;
  started?: Instant | null;
  finished?: Instant | null;
  updated: Instant;
  blockedReason?: string | null;
}

export interface CurrentStep {
  id: number;
  title: string;
  state: StepState | (string & {});
}

export interface PlanSummary {
  done: number;
  total: number;
  current?: CurrentStep | null;
  blocker?: string | null;
  eta?: string | null;
  updated?: Instant | null;
  unplannedTurn?: Instant | null;
}

export interface Plan {
  steps: PlanStep[];
  summary: PlanSummary;
}

export interface Issue {
  id: number;
  key: string;
  title: string;
  body?: string | null;
  owner: string;
  status: TaskStatus;
  goal?: number | null;
  project?: string | null;
  priority: number;
  due?: Day | null;
  today: boolean;
  pid?: number | null;
  hard?: boolean | null;
  size?: string | null;
  deadline?: Day | null;
  decideBy?: Day | null;
  hardDeadline?: boolean | null;
  score?: number | null;
  decision?: Decision | null;
  action?: string | null;
  updated: Instant;
  doneAt?: Instant | null;
  last?: string | null;
  artifacts?: TaskArtifact[] | null;
  live?: TaskLive | null;
  parent?: number | null;
  progress?: number | null;
  total?: number | null;
  unit?: string | null;
  sub?: TaskRollup | null;
  area?: number | null;
  kind?: string | null;
  landed?: string | null;
  fixedBy?: number | null;
  eta?: string | null;
  ultra?: boolean | null;
  model?: string | null;
  tracked?: boolean;
  parkedUntil?: Instant | null;
  agent?: string | null;
  agents?: AgentsLine | null;
  history?: TaskMoment[] | null;
  subtasks?: Issue[] | null;
  findings?: Issue[] | null;
  links?: TaskLink[] | null;
  runs?: RunInfo[] | null;
  sessions?: RunnerSession[] | null;
  ultraRun?: UltraRun | null;
  plan?: PlanSummary | null;
  section?: TaskState | null;
  threadRoom?: number | null;
  spaceId?: number | null;
  channelId?: number | null;
}

export interface TaskPage extends Issue {
  fullPlan?: Plan | null;
  thread?: ThreadMeta | null;
}

export interface TasksQuery {
  q?: string;
  limit?: number;
  project?: number | "none";
  closed?: boolean;
  archived?: boolean;
  area?: number;
  status?: TaskStatus[];
  owner?: Author;
  spaceId?: number;
  channelId?: number;
}

export interface NewTaskRequest {
  title?: string | null;
  body?: string | null;
  from?: string | null;
  spaceId?: number | null;
  channelId?: number | null;
  parentId?: number | null;
}

export interface NewTaskReply {
  ok: boolean;
  id: number;
  key: string;
}

export interface TaskPatch {
  title?: string | null;
  spaceId?: number | null;
  channelId?: number | null;
}

export interface TodaySpace {
  spaceId: number;
  name: string;
  tasks: number[];
}

export interface TasksPage {
  tasks: Issue[];
}

export interface TaskMessageRequest {
  text: string;
  files: ChatFile[];
}

export interface TaskMessageResult {
  ok: boolean;
  to?: Author | "worker" | "session";
  session?: string;
  queued?: boolean;
  error?: string;
}

export interface Goal {
  id: number;
  title: string;
  why: string;
  rank: number;
  status?: string | null;
  short?: string | null;
  at?: Instant | null;
  deadline?: Day | null;
  nudgeSnoozedUntil?: string | null;
  week: Record<Author, number>;
}

export interface Project {
  id: number;
  name: string;
  goal?: number | null;
  priority: number;
  kind: string;
  deadline?: Day | null;
  hard: boolean;
  status: "active" | "paused" | "archived" | "done";
  pausedUntil?: Day | null;
  open: number;
  doneWeek: number;
  health?: "on_track" | "at_risk" | "late" | null;
  next?: Day | null;
  hoursLeft: number;
}

export type AreaState = "done" | "working" | "needs_you" | "not_started";

export interface AreaNode {
  id: number;
  title: string;
  owner: string;
  status: string;
  state: AreaState;
  action?: string;
  due?: string;
  doneAt?: string;
  findings?: { total: number; open: number };
  kids: AreaNode[];
}

export interface AreaFinding {
  id: number;
  title: string;
  landed: string;
  scan: number;
  scanTitle: string;
  fixedBy?: number;
  fixedByTitle?: string;
  fixedByStatus?: string;
}

export interface AreaTree {
  id: number;
  pid: number;
  name: string;
  status: "active" | "paused" | "done";
  goal?: string;
  about?: string;
  state: AreaState;
  counts: { done: number; working: number; needsYou: number; notStarted: number };
  questions: AreaNode[];
  findings: {
    total: number;
    landed: number;
    partly: number;
    notLanded: number;
    superseded: number;
    unchecked: number;
    unlanded: AreaFinding[];
  };
  tree: AreaNode[];
}

export interface Todo {
  id: number;
  goal?: number | null;
  text: string;
  who: string;
  today: boolean;
  done?: Instant | null;
}

export interface Report {
  concern?: { title: string; why: string } | null;
  weeks: number[];
  weekStarts?: Day[] | null;
  since?: Day | null;
  goals: {
    id: number;
    title: string;
    short?: string | null;
    done: number;
    projects: { id: number; name: string; doneWeek: number; open: number; health?: string | null }[];
  }[];
  done: { id: number; title: string; owner: string; project?: string | null }[];
}
