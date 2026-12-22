import type { ThemeChoice } from "@/design-system/theme/types.ts";
import type { ServerHandshake } from "../compat.ts";
import type { Approval } from "./approvals.ts";
import type { CloudVmStateSummary } from "./cloudVm.ts";
import type { LiveScreenStateSummary } from "./liveScreen.ts";
import type {
  AnchorThread,
  BusySendMode,
  ChatMsg,
  Live,
  NodeCard,
  NodeLink,
  PinnedMessage,
  QueuedMessage,
  RoomContextUsage,
  ThreadMeta,
} from "./chat.ts";
import type { AuthInfo, Instant } from "./common.ts";
import type { Account, AssistantAccount, ClaudeAccount, EmberName, TargetBadge, UsageRow } from "./runtime.ts";
import type { RoomNotificationPrefs } from "./roomNotifications.ts";
import type { ExternalConnection } from "./scopes.ts";
import type { AgentNow, Execution, ExternalThread, RunnerSession } from "./sessions.ts";
import type { AreaTree, Goal, Issue, NeedsCount, Project, Report, TaskView, Todo, TodaySpace } from "./tasks.ts";
import type {
  AgentRow,
  BackgroundJob,
  BrowserInfo,
  Checkin,
  ChromePairing,
  ChromeProfile,
  Handed,
  HealthNow,
  RoomRow,
  Source,
  Watch,
  WorkRow,
} from "./workspace.ts";

export interface OpenSecondState extends ServerHandshake {
  on: boolean;
  busy: boolean;
  live?: Live | null;
  push?: boolean;
  unread: boolean;
  pending: number;
  checkins?: Checkin[];
  tasks?: BackgroundJob[] | null;
  browser?: BrowserInfo | null;
  recording?: { id: string; title: string; at: Instant } | null;
  health?: HealthNow | null;
  auth?: AuthInfo | null;
  followed?: Handed[] | null;
  watches?: Watch[] | null;
  did?: { time: string; at: Instant; text: string }[];
  chat: ChatMsg[];
  earlier: boolean;
  account?: Account | null;
  healthAt?: Instant | null;
  goals?: Goal[] | null;
  todos?: Todo[] | null;
  issues?: Issue[] | null;
  projects?: Project[] | null;
  areas?: AreaTree[] | null;
  today?: number[] | null;
  todaySpaces?: TodaySpace[] | null;
  report?: Report | null;
  working?: WorkRow[] | null;
  voice?: boolean | null;
  awareness?: Source[] | null;
  room: number;
  rooms?: RoomRow[] | null;
  sessions?: RunnerSession[] | null;
  mySessions?: RunnerSession[] | null;
  agentsNow?: AgentNow[] | null;
  /** The work going on as one list; older servers don't send it. */
  executions?: Execution[] | null;
  t3Running?: ExternalThread[] | null;
  accounts?: ClaudeAccount[] | null;
  usage?: UsageRow[] | null;
  assistantAccount?: AssistantAccount | null;
  chrome?: ChromeProfile[] | null;
  chromePairing?: ChromePairing[] | null;
  chromeLatest?: string | null;
  ui?: {
    hideGoals?: boolean | null;
    hideProjects?: boolean | null;
    taskPlans?: boolean | null;
  } | null;
  builds?: { ios?: number | null; mac?: number | null } | null;
  theme?: ThemeChoice | null;
  emberName?: EmberName | null;
  roomTarget?: TargetBadge | null;
  roomNotifications?: RoomNotificationPrefs | null;
  agents?: AgentRow[] | null;
  approvals?: Approval[] | null;
  needs?: NeedsCount | null;
  taskViews?: TaskView[] | null;
  thread?: ThreadMeta | null;
  taskThreads?: AnchorThread[] | null;
  nodeCard?: NodeCard | null;
  nodeLinks?: NodeLink[] | null;
  /** Pinned messages in the open room, newest-pinned first. */
  pinned?: PinnedMessage[] | null;
  /** The open room's queued user messages waiting behind the running turn, FIFO order. */
  queued?: QueuedMessage[];
  /** What sending a message does while a room is busy (`null`/`undefined` defaults to `"queue"`). */
  busySendMode?: BusySendMode | null;
  /** Latest tracked conversation context window usage for the open room. */
  roomContext?: RoomContextUsage | null;
  /** Whether the client should show the optional conversation context indicator (`true` when absent). */
  showContextIndicator?: boolean | null;
  /** Additive summary of managed zero-open-ports cloud VMs. */
  cloudVms?: CloudVmStateSummary | null;
  /** Additive summary of open live-screen sessions. */
  liveScreen?: LiveScreenStateSummary | null;
  /** The Scopes the person starred, in the order starred (ADR 0045; older servers leave it out). */
  starred?: number[] | null;
  /** Every standing external connection: people from outside a Space let into one of its Scopes. */
  externalConnections?: ExternalConnection[] | null;
}
