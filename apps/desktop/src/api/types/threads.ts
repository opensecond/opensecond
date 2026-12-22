import type { Approval } from "./approvals.ts";
import type { ChatFile, ChatMsg, Live, QuoteInput } from "./chat.ts";
import type { Day, Instant } from "./common.ts";
import type { DelegationState } from "./delegation.ts";
import type { RoomTarget } from "./runtime.ts";
import type { AttentionSurface, CanonicalThreadGroup, CanonicalThreadState, SuperviseWorkState } from "./sessions.ts";
import type { Decision, Plan, PlanSummary, RunInfo, TaskArtifact, TaskLink, TaskMoment, TaskStatus } from "./tasks.ts";

export type ThreadStatus = "active" | "needs_you" | "done" | "parked" | "archived" | (string & {});

export type ExecutionActivity = "idle" | "thinking" | "running_tools" | "waiting_input" | "error" | (string & {});

export type ThreadAssigneeKind = "human" | "agent";

export interface AssignThreadRequest {
  assigneeKind: ThreadAssigneeKind;
  assigneeAgentId?: string | null;
  guest?: boolean;
  handoffNote?: string | null;
  transferWorktree?: boolean;
}

export interface AssignThreadResponse {
  threadId: number;
  assigneeKind: ThreadAssigneeKind;
  assigneeAgentId?: string | null;
  previousAgentId?: string | null;
  fenceToken: number;
  withdrawnApprovals: number;
}

export interface ThreadWorkFacet {
  taskId: number;
  key: string;
  brief?: string | null;
  owner: string;
  assigneeKind?: ThreadAssigneeKind | null;
  assigneeAgentId?: string | null;
  fenceToken?: number | null;
  delegationState?: DelegationState | null;
  fanoutGroupId?: string | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
  priority: number;
  size?: string | null;
  due?: Day | null;
  hard?: boolean;
  deadline?: Day | null;
  goal?: number | null;
  project?: number | null;
  today?: boolean;
  parkedUntil?: string | null;
  eta?: string | null;
  model?: string | null;
  tracked?: boolean;
  ultra?: boolean;
  progress?: number;
  total?: number;
  unit?: string;
  taskStatus: TaskStatus;
  action?: string | null;
  decision?: Decision | null;
  plan?: PlanSummary | null;
}

export interface ThreadExecutionLease {
  sessionId?: string | null;
  policy?: string | null;
  machine?: string | null;
  place?: string | null;
  worker?: boolean;
  doing?: string | null;
  runner?: string | null;
  since?: Instant | null;
  liveScreen?: string | null;
}

export interface ThreadSummary {
  id: number;
  handle: string;
  title: string;
  spaceId: number;
  channelId: number;
  parentThreadId?: number | null;
  anchorMessageId?: number | null;
  anchorPreview?: string | null;
  status: ThreadStatus;
  activity: ExecutionActivity;
  workState?: SuperviseWorkState | null;
  threadGroup: CanonicalThreadGroup;
  threadState: CanonicalThreadState;
  surface: AttentionSurface;
  drawerLead?: string | null;
  statusLabel: string;
  statusSummary: string;
  agentId?: string | null;
  assigneeKind?: ThreadAssigneeKind | null;
  assigneeAgentId?: string | null;
  fenceToken?: number | null;
  delegationState?: DelegationState | null;
  fanoutGroupId?: string | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
  pinned?: boolean;
  unread: number;
  replies: number;
  lastMessage?: string | null;
  lastAt?: Instant | null;
  createdAt: Instant;
  updatedAt: Instant;
  work?: ThreadWorkFacet | null;
  execution?: ThreadExecutionLease | null;
}

export interface ThreadDetail extends ThreadSummary {
  messages: ChatMsg[];
  earlier: boolean;
  live?: Live | null;
  plan?: Plan | null;
  approvals?: Approval[];
  artifacts?: TaskArtifact[];
  links?: TaskLink[];
  runs?: RunInfo[];
  subThreads?: ThreadSummary[];
  history?: TaskMoment[];
}

export interface ThreadListQuery {
  spaceId?: number;
  channelId?: number;
  status?: string;
  activity?: string;
  q?: string;
  includeArchived?: boolean;
  limit?: number;
}

export interface ThreadListResponse {
  threads: ThreadSummary[];
  total: number;
}

export interface CreateThreadRequest {
  title: string;
  channelId?: number;
  spaceId?: number;
  parentThreadId?: number;
  anchorMessageId?: number;
  brief?: string;
  initialMessage?: string;
  files?: ChatFile[];
  owner?: string;
  model?: string;
  target?: RoomTarget;
  priority?: number;
  deadline?: Day;
  hard?: boolean;
  goal?: number;
  size?: string;
  today?: boolean;
  parkedUntil?: string;
  start?: boolean;
  agentId?: string;
}

export interface UpdateThreadRequest {
  title?: string;
  status?: ThreadStatus;
  pinned?: boolean;
  parkedUntil?: string | null;
  brief?: string | null;
  stop?: boolean;
  start?: boolean;
}

export interface UpdateThreadWorkRequest {
  brief?: string | null;
  priority?: number;
  deadline?: Day | null;
  hard?: boolean;
  goal?: number | null;
  size?: string | null;
  today?: boolean;
  parkedUntil?: string | null;
  eta?: string | null;
  model?: string | null;
  owner?: string;
  status?: ThreadStatus;
  taskStatus?: TaskStatus;
  tracked?: boolean;
  ultra?: boolean;
  progress?: number;
  total?: number;
  unit?: string;
  action?: string | null;
  decideChoice?: string;
}

export interface SendThreadMessageRequest {
  text: string;
  files?: ChatFile[];
  replyTo?: number;
  replyQuote?: string;
  quotes?: QuoteInput[];
  sendNow?: boolean;
}

export interface SendThreadMessageReply {
  ok: boolean;
  threadId?: number | null;
  handle?: string | null;
  messageId?: number | null;
  taskId?: number | null;
  sessionId?: string | null;
  delivery: string;
  queued: boolean;
  started: boolean;
  status: ThreadStatus;
  activity: ExecutionActivity;
}
