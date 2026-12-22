import type { Author } from "../wire.ts";
import type { BusySendMode, QueueEdit, QueueTarget } from "./chat.ts";
import type { AgentBrainView, AgentBrainWrite } from "./compute.ts";
import type { Day, Instant } from "./common.ts";
import type { EngineInfo } from "./providers.ts";
import type { AssistantAccount, UsageRow } from "./runtime.ts";
import type { RoomNotificationPrefs } from "./roomNotifications.ts";
import type { AgentPrincipalKind, AgentSpaceRelation, ChannelVisibility, ExternalConnection, ScopeAgent, ScopeKind } from "./scopes.ts";
import type { Issue, TaskArtifact, TaskLive, NeedKind } from "./tasks.ts";

export interface RoomRow {
  id: number;
  name: string;
  project?: number | null;
  goal?: number | null;
  unread: number;
  needs: number;
  ask?: string | null;
  askId?: number | null;
  busy: boolean;
  doing?: string | null;
  /** The Agents taking a turn there now, by id: its own and any working on their own lanes beside it. */
  working?: string[];
  last?: string | null;
  lastAt?: Instant | null;
  lastMine?: boolean | null;
  lastId?: number | null;
  active: boolean;
  status?: string | null;
  pausedUntil?: Day | null;
  parent?: number | null;
  task?: number | null;
  anchor?: number | null;
  notifications?: RoomNotificationPrefs | null;
  /** Its Space (`1`: the Personal Space). Older servers leave the Scope fields out. */
  space?: number | null;
  /** `public` (a `#` Channel) or `private` (a `🔒` one); private when left out. */
  visibility?: ChannelVisibility | null;
  kind?: ScopeKind | null;
  starred?: boolean | null;
  /** Its Agents and their modes. */
  agents?: ScopeAgent[] | null;
  /** The people from outside its Space let into it. */
  externalConnections?: ExternalConnection[] | null;
}

export interface WorkRow {
  id: string;
  kind: "task" | "thread";
  task?: number | null;
  machine?: string | null;
  thread?: string | null;
  title: string;
  pid?: number | null;
  area?: number | null;
  who: string;
  state: string;
  progress?: string | null;
  line?: string | null;
  at?: Instant | null;
  eta?: string | null;
  ask?: string | null;
  last?: string | null;
  action?: string | null;
  options?: string[] | null;
  draft?: boolean | null;
  need?: NeedKind | null;
  live?: TaskLive | null;
  thumb?: string | null;
  reply?: TaskArtifact | null;
  asked?: Instant | null;
  checked?: Instant | null;
  decideBy?: Day | null;
  hardBy?: boolean | null;
  paused?: boolean | null;
}

export interface Source {
  id: string;
  name: string;
  detail: string;
  at?: Instant | null;
  error?: string | null;
  state: "ok" | "stale" | "down";
}

export interface HealthNow {
  date: Day;
  steps?: number | null;
  exerciseMin?: number | null;
  moveMin?: number | null;
  stepsTarget: number;
  at?: Instant | null;
  project?: number | null;
  tasks: { id: number; target: number }[];
}

export interface Checkin {
  at: Instant;
  why: string;
}

export interface Watch {
  id: number;
  title?: string | null;
  what: string;
  every: number;
  until: Instant;
  nextAt: Instant;
  note: string;
  noteAt?: Instant | null;
}

export interface Handed {
  id: string;
  machine: string;
  why: string;
  at: Instant;
  thread?: { status: string; title: string; project: string } | null;
}

export interface BackgroundJob {
  id: string;
  description: string;
  type: string;
  status: string;
  startedAt: Instant;
  endedAt?: Instant | null;
  summary?: string | null;
}

export interface SettingsChange {
  room?: number;
  on?: boolean;
  interrupt?: true;
  cancelCheckin?: Instant;
  stopWatch?: number;
  stopTask?: string;
  todoDone?: number;
  done?: boolean;
  todoPark?: number;
  until?: Instant | null;
  taskArchive?: number;
  taskUnarchive?: number;
  taskDecide?: number;
  choice?: string;
  ui?: { hideGoals?: boolean; hideProjects?: boolean };
  authRevoke?: number;
  xPosted?: number;
  option?: number;
  factSet?: { id?: string; category: string; title: string; text: string; project?: string | null };
  personSet?: { id: string; important: boolean };
  factDrop?: string;
  factForget?: { id: string; pieces?: number[] };
  factConfirm?: string;
  factProfile?: { id: string; profile: "pin" | "hide" | null };
  memoryNightly?: boolean;
  trialDrop?: number;
  trialKeep?: number;
  taskStart?: number;
  taskStop?: number;
  taskCreate?: string;
  owner?: Author;
  body?: string;
  size?: string;
  deadline?: Day;
  ultra?: boolean;
  goal?: number;
  project?: number;
  spaceId?: number | null;
  channelId?: number | null;
  projectSet?: {
    id: number;
    priority?: number;
    deadline?: Day | null;
    hard?: boolean;
    status?: string;
    pausedUntil?: Day;
  };
  taskSet?: {
    id: number;
    deadline?: Day | null;
    hard?: boolean;
    size?: string | null;
    project?: number;
    decideBy?: Day | null;
    body?: string;
    ultra?: boolean;
    model?: string;
    owner?: Author;
    spaceId?: number | null;
    channelId?: number | null;
  };
  busySendMode?: BusySendMode;
  showContextIndicator?: boolean;
  queueCancel?: QueueTarget;
  queueRunNow?: QueueTarget;
  queueEdit?: QueueEdit;
}

export interface BrowserTab {
  id: number;
  url: string;
  title: string;
  active: boolean;
}

export interface BrowserInfo {
  connected: boolean;
  url: string;
  title: string;
  driver?: string | null;
  task?: number | null;
  control: "agent" | "owner" | (string & {});
  handoff?: string | null;
  at?: Instant | null;
  error?: string | null;
  fileRequest?: { multiple: boolean; at: Instant } | null;
  tabs?: BrowserTab[] | null;
  chromeUI?: boolean | null;
  device?: string | null;
}

export interface BrowserSession {
  ok?: boolean;
  url: string | null;
  user: string;
  password: string;
  mode: "control" | "view";
  screen?: { width: number; height: number } | null;
}

export type BrowserInput =
  | { kind: "takeover"; device: string }
  | { kind: "handback" }
  | { kind: "back" | "forward" | "reload" | "newtab" }
  | { kind: "go"; url: string }
  | { kind: "tab"; id: number }
  | { kind: "closetab"; id?: number }
  | { kind: "chrome"; show: boolean };

export interface ChromeProfile {
  id: number;
  name: string;
  label: string;
  email: string | null;
  machine: string | null;
  os: string | null;
  version: string | null;
  browser: string | null;
  outdated: boolean;
  connected: boolean;
  seen: Instant | null;
  created: Instant;
  grant: { until: Instant | null; task: number | null; by: string } | null;
  paused: { why: string; until: number } | null;
  control: "agent" | "owner" | (string & {});
  handoff: string | null;
  task: number | null;
  tasks: number[];
}

export interface ChromePairing {
  code: string;
  link: string;
  label: string;
  name: string;
  device: number | null;
  until: Instant;
  paired: boolean;
}

export type ChromeAction =
  | { kind: "add"; label: string }
  | { kind: "repair"; id: number }
  | { kind: "rename"; id: number; label: string }
  | { kind: "drop"; id: number }
  | { kind: "revoke"; id: number }
  | { kind: "unpair"; id: number }
  | { kind: "cancel"; code: string }
  | { kind: "handback"; id: number }
  | { kind: "pause"; id: number; minutes?: number | null }
  | { kind: "takeover"; id: number };

export interface ChromeReply {
  ok: boolean;
  chrome?: ChromeProfile[];
  chromePairing?: ChromePairing[];
  chromeLatest?: string | null;
  pairing?: ChromePairing | null;
}

export type MachineState = "ok" | "warn" | "low" | "stale" | "offline" | "unknown" | (string & {});

export interface MachineWarning {
  level: "warn" | "low" | "critical" | (string & {});
  text: string;
}

export interface MachineCpu {
  cores?: number | null;
  load1?: number | null;
  usage?: number | null;
}

export interface MachineMemory {
  total?: number | null;
  available?: number | null;
  used?: number | null;
  swapTotal?: number | null;
  swapUsed?: number | null;
  pressure?: "normal" | "warn" | "critical" | (string & {}) | null;
}

export interface GpuProcess {
  pid?: number | null;
  name?: string | null;
  mem?: number | null;
  unit?: string | null;
  user?: string | null;
}

export interface MachineGpu {
  index?: number | null;
  name?: string | null;
  util?: number | null;
  memUsed?: number | null;
  memTotal?: number | null;
  temp?: number | null;
  power?: number | null;
  cores?: number | null;
  shared?: boolean | null;
  procs?: GpuProcess[];
}

export interface MachineDisk {
  path?: string | null;
  total?: number | null;
  free?: number | null;
}

export interface MachineBattery {
  percent?: number | null;
  plugged?: boolean | null;
  state?: string | null;
  minutesLeft?: number | null;
}

export interface RunnerCap {
  name?: string | null;
  used?: number | null;
  high?: number | null;
  max?: number | null;
  by?: string | null;
}

export interface MachineRunner {
  sessions?: number | null;
  queued?: number | null;
  open?: number | null;
  claude?: number | null;
  claudeRss?: number | null;
  rss?: number | null;
  cap?: RunnerCap | null;
}

export interface MachineSession {
  id: string;
  title?: string | null;
  status?: string | null;
  running: boolean;
  doing?: string | null;
  account?: string | null;
  accountName?: string | null;
  used5h?: number | null;
  used7d?: number | null;
  limitedUntil?: Instant | null;
}

export interface MachinePoint {
  at?: Instant | null;
  cpu?: number | null;
  load?: number | null;
  memAvail?: number | null;
  gpu?: number | null;
  vram?: number | null;
  diskFree?: number | null;
}

export interface Machine {
  id: string;
  name: string;
  host?: string | null;
  platform?: string | null;
  state: MachineState;
  status: string;
  seen?: Instant | null;
  age?: number | null;
  placeable?: boolean | null;
  skipWhy?: string | null;
  warnings?: MachineWarning[];
  cpu?: MachineCpu | null;
  memory?: MachineMemory | null;
  gpus?: MachineGpu[];
  disks?: MachineDisk[];
  battery?: MachineBattery | null;
  runner?: MachineRunner | null;
  sessions?: MachineSession[];
  history?: MachinePoint[] | null;
}

export interface MachineThresholds {
  minAvailableGb: number;
  minFreeDiskGb: number;
  maxLoadPerCore: number;
  alertDiskGb: number;
  warnDiskPct: number;
  minCapRoomGb: number;
  staleSeconds: number;
  offlineSeconds: number;
}

export interface MachinesPage {
  at: Instant;
  thresholds?: MachineThresholds | null;
  machines: Machine[];
}

export interface JobActivity {
  text: string;
  at?: Instant | null;
  from?: string;
}

export interface JobTask {
  id: number;
  title: string;
  status: string;
}

export interface Job {
  id: string;
  machine?: string;
  place?: string;
  kind?: string;
  name?: string | null;
  title?: string;
  what?: string;
  pid?: number | null;
  task?: number | JobTask | null;
  tasks?: number[];
  linked?: string | null;
  key?: string | null;
  taskTitle?: string | null;
  foundBy?: string | null;
  state: string;
  since?: Instant | null;
  ended?: Instant | null;
  exit?: string | null;
  cpu?: number | null;
  cpuTime?: number | null;
  memory?: number | null;
  last?: JobActivity | null;
  file?: JobActivity | null;
  active?: Instant | null;
  cwd?: string | null;
  command?: string | null;
  ports: number[];
  stop: boolean;
  clear: boolean;
}

export interface JobsPage {
  at: Instant;
  jobs: Job[];
  mac?: { ok?: boolean; online?: boolean; error?: string | null } | null;
}

export interface JobAction {
  machine?: string;
  id: string;
  action: "stop" | "clear" | (string & {});
}

export interface ScheduledTaskRef {
  id: number;
  key: string;
  title: string;
}

export interface ScheduledItem {
  id: string;
  kind: string;
  title: string;
  nextAt?: Instant | null;
  repeat?: string | null;
  room: number;
  note?: string | null;
  noteAt?: Instant | null;
  tasks: ScheduledTaskRef[];
  watch?: number | null;
  checkin?: Instant | null;
}

export interface ScheduledPage {
  items: ScheduledItem[];
}

export interface CalendarEvent {
  id: string;
  title: string;
  start: Instant;
  end: Instant;
  allDay: boolean;
  calendar: string;
  location?: string | null;
  notes?: string | null;
  people: number;
  day: Day;
  kind: string;
}

export interface CalendarItem {
  kind: string;
  day: Day;
  task?: number | null;
  key?: string | null;
  project?: number | null;
  title: string;
  hard: boolean;
  status?: Issue["status"] | null;
  count?: number | null;
  action?: string | null;
  later?: boolean | null;
}

export interface CalendarPage {
  from: Day;
  to: Day;
  events: CalendarEvent[];
  items: CalendarItem[];
  note?: string | null;
  at: Instant;
}

export interface Note {
  uid: string;
  who: Author;
  day: Day;
  at: Instant;
  text: string;
  created: Instant;
  updated: Instant;
}

export interface NotesPage {
  notes: Note[];
}

export interface NoteSave {
  uid: string;
  text: string;
  at?: Instant;
}

export interface NoteSaved {
  ok: boolean;
  note: Note | null;
}

export interface DarkMessage {
  id: number;
  mine?: boolean;
  role?: "user" | "assistant";
  text: string;
  at: Instant;
}

export interface RunnerRow {
  name: string;
  place?: string | null;
  platform?: string | null;
  version?: string | null;
  connected?: boolean;
  lastSeen?: Instant | null;
  /** The engines it has; left out by servers that don't say. */
  engines?: EngineInfo[];
}

export interface RunnersPage {
  runners: RunnerRow[];
}

export interface RunnerCode {
  code: string;
  expiresAt: Instant;
  server: string;
  reachable: boolean;
  install: {
    command: string;
    shell: string;
    powershell: string;
  };
}

export interface ForgetPiece {
  id: number;
  source: string;
  title: string;
  text: string;
  place: string;
  at?: Instant | null;
}

export interface ForgetPreview {
  fact: Fact;
  pieces: ForgetPiece[];
}

export interface LoopReport {
  lag: number;
  slow: { name: string; ms: number; at?: Instant }[];
}

export interface WaitlistEntry {
  id: string;
  joined: boolean;
  joinedAt?: Instant | null;
}

export interface NewAgentRequest {
  id: string;
  name: string;
  persona?: string | null;
  principal: string;
  room?: number;
  homeSpace?: number | null;
  principalKind?: AgentPrincipalKind | null;
  brain?: AgentBrainWrite | null;
  project?: number | null;
  spendCapCents?: number | null;
  enabled?: boolean;
  workerShell?: boolean;
}

export interface DarkRoom {
  model: string;
  where?: string | null;
  busy: boolean;
  chat: DarkMessage[];
}

export interface DarkEvent {
  thinking?: boolean | null;
  delta?: string | null;
  done?: DarkMessage | null;
  error?: string | null;
}

export interface SetupItem {
  id: string;
  state: string;
  detail?: string | null;
}

import type { AttentionSurface } from "./sessions.ts";

export interface SetupPage {
  items: SetupItem[];
}

export type AgentVisibilityMode = "auto" | "home_direct" | "team_drawer";
export type AgentEscalationPolicy = "one_hop" | "direct_owner" | "manager_only";
export type BudgetBrakeStatus = "ok" | "soft_warn" | "hard_brake";
export type AgentRoleTier = "chief" | "lead" | "specialist";

export interface AgentBudgetSummary {
  limitCents?: number | null;
  ownSpentCents: number;
  subtreeSpentCents: number;
  utilizationPct?: number | null;
  brake: BudgetBrakeStatus;
}

export interface AgentWorkSummary {
  needsYou: number;
  homeDirect: number;
  teamDrawer: number;
  escalated: number;
  active: number;
  directReports: number;
  descendants: number;
}

export interface AgentRow {
  id: string;
  name: string;
  principal: string;
  room: number | null;
  dmRoomId?: number | null;
  maxConcurrentThreads?: number;
  homeSpace?: number | null;
  principalKind?: AgentPrincipalKind | null;
  enabled: boolean;
  pendingApprovals: number;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  reportsTo?: string | null;
  roleTier?: AgentRoleTier | null;
  depth?: number | null;
  visibilityMode?: AgentVisibilityMode | null;
  escalationPolicy?: AgentEscalationPolicy | null;
  escalationNote?: string | null;
  budgetLimitCents?: number | null;
  budgetSpentCents?: number;
  budget?: AgentBudgetSummary | null;
  workSummary?: AgentWorkSummary | null;
}

export interface Agent extends AgentRow {
  persona?: string | null;
  project?: number | null;
  spendCapCents?: number | null;
  spendCurrency?: string | null;
  workerShell?: boolean;
  relation?: AgentSpaceRelation | null;
  brain?: AgentBrainView | null;
}

export interface AgentsQuery {
  space?: number;
  principalKind?: AgentPrincipalKind;
  includeGuests?: boolean;
  includeDisabled?: boolean;
}

export interface AgentsPage {
  agents: Agent[];
}

export type ChannelKind = "slack" | "whatsapp" | "app";

export interface Policy {
  kind: string;
  approver: string;
  approvers?: string[];
}

export interface PoliciesRequest {
  policies: Policy[];
}

export interface AgentPage {
  agent: Agent;
  policies: Policy[];
}

export interface SpinOutThreadRequest {
  title: string;
  brief?: string | null;
  assignToSelf?: boolean;
}

export interface AgentDmRequest {
  message?: string | null;
  spinOutThread?: SpinOutThreadRequest | null;
}

export interface AgentDmResponse {
  agentId: string;
  dmRoomId?: number | null;
  created: boolean;
  threadId?: number | null;
}

export interface AgentChange {
  name?: string;
  persona?: string | null;
  principal?: string;
  enabled?: boolean;
  workerShell?: boolean;
  principalKind?: AgentPrincipalKind | null;
  reportsTo?: string | null;
  budgetLimitCents?: number | null;
  budgetSpentCents?: number;
  visibilityMode?: AgentVisibilityMode;
  escalationPolicy?: AgentEscalationPolicy;
  escalationNote?: string | null;
  maxConcurrentThreads?: number;
}

export interface AgentSupervisionChange {
  reportsTo?: string | null;
  budgetLimitCents?: number | null;
  budgetSpentCents?: number;
  visibilityMode?: AgentVisibilityMode;
  escalationPolicy?: AgentEscalationPolicy;
  enabled?: boolean;
}

export type AgentSupervisionAction = "pause" | "resume" | "escalate" | "takeover" | "resolve";

export interface AgentSupervisionActionRequest {
  action: AgentSupervisionAction;
  reason?: string;
}

export interface AgentSupervisionActionResponse {
  agent: AgentPage;
  escalationTarget?: string | null;
  wakesHuman: boolean;
  lineage: string[];
}

export interface Approver {
  id: string;
  name: string;
  slackWorkspace?: string | null;
  slackUser?: string | null;
  webhookUrl?: string | null;
  webhookSecret?: string | null;
  link: boolean;
}

export interface ApproverChange {
  name?: string;
  slackWorkspace?: string | null;
  slackUser?: string | null;
  webhookUrl?: string | null;
  webhookSecret?: string | null;
  link?: boolean;
}

export interface ApproversPage {
  approvers: Approver[];
}

export interface TrustedRequester {
  requester: string;
  agent?: string | null;
  channel_kind?: ChannelKind | null;
  workspace?: string | null;
  user?: string | null;
}

export interface TrustedRequestersPage {
  requesters: TrustedRequester[];
}

export interface Fact {
  id: string;
  category: string;
  title: string;
  text: string;
  source: string;
  updated: Instant;
  now?: string;
  nowAt?: Instant;
  important?: boolean;
  chats?: string[];
  project?: string;
  origin?: string;
  from?: string;
  pending?: boolean;
  profile?: "pin" | "hide";
  confidence?: string | null;
  valid?: string | null;
  supersededBy?: string | null;
  authority?: string | null;
  groundingStatus?: string | null;
  groundingReceiptId?: string | null;
  spaceId?: number | null;
  shared?: boolean;
  scopeId?: string | null;
  retentionHealth?: string | null;
  belowThreshold?: boolean | null;
}

export interface Lesson {
  id: number;
  text: string;
  at: Instant;
}

export interface TrialRule {
  id: number;
  text: string;
  at: Instant;
  ends: Instant;
  said: string;
  lesson?: string;
}

export interface FactsPage {
  facts: Fact[];
  lessons?: Lesson[];
  trials?: TrialRule[];
}

export interface SwitchPage {
  at: Instant;
  account: string | null;
  live: boolean;
  mcp: {
    name: string;
    state: "connected" | "failed" | "needs-auth" | "pending" | "disabled" | "off" | "unknown";
    error: string | null;
    source: string | null;
    kind: string | null;
    on: boolean;
    fixed: boolean;
    note: string | null;
  }[];
  skills: { name: string; description: string; source: string; on: boolean }[];
  note: string | null;
}

export type SwitchAction = { kind: "mcp" | "skill"; name: string; on: boolean } | { kind: "reconnect"; name: string };

export interface Environment {
  id: string;
  group: string;
  name: string;
  icon: string;
  tint: string;
  state: "ok" | "warn" | "down" | "off";
  status: string;
  detail: string;
  at?: Instant;
  legacy?: boolean;
  facts: { label: string; value: string; state?: string }[];
  lists: { title: string; items: { name: string; value?: string; note?: string; state?: string }[]; empty?: string }[];
  error?: string;
  hint?: string;
  actions: { id: string; label: string }[];
  lastError?: { error: string; at: Instant };
}

export interface EnvironmentsPage {
  at: Instant;
  summary: { ok: number; warn: number; down: number };
  groups: { id: string; title: string; footer?: string; items: Environment[] }[];
  note?: string;
  link?: string;
}

export type AssistantUsageContext = { assistantAccount?: AssistantAccount; usage?: UsageRow[] };

export interface MacStatus {
  online: boolean;
  locked?: boolean;
  idle?: number | null;
}

export interface WhatsAppChat {
  id: string;
  kind: string;
  name: string;
  status: string;
  room: string;
  topics?: string | null;
  task?: string | null;
}

export interface WhatsAppSentLine {
  chat?: string | null;
  at?: string | null;
  text?: string | null;
}

export interface WhatsAppState {
  on: boolean;
  state: string;
  number?: string | null;
  error?: string | null;
  linking: boolean;
  chats: WhatsAppChat[];
  sent: WhatsAppSentLine[];
}

export interface WhatsAppLink {
  need?: string | null;
  code?: string | null;
  qr?: string | null;
  error?: string | null;
  text: string;
}

export interface WhatsAppSwitched {
  ok: boolean;
  text: string;
}

export interface WhatsAppRequest {
  kind?: "on" | "off" | "link" | "qr" | "link-task" | "status" | (string & {});
  by?: string;
  task?: number;
  phone?: string;
}
