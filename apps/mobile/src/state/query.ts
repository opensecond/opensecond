import { QueryClient } from "@tanstack/react-query";
import type {
  AcpRegistryQuery,
  ApprovalsQuery,
  FailoverHistoryQuery,
  RunnerMachine,
  TaskQueryRequest,
  TasksQuery,
  ThreadListQuery,
} from "@/api";

/** Server data: one cache for the app, importable outside React. */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: { staleTime: 10_000, retry: 2, retryDelay: (failures) => Math.min(1_000 * 2 ** failures, 4_000) },
  },
});

export function normalizeAcpRegistryQuery(query: AcpRegistryQuery = {}): AcpRegistryQuery {
  const q = query.q?.trim();
  return {
    ...(q ? { q } : {}),
    ...(query.device ? { device: query.device } : {}),
    ...(query.limit !== undefined ? { limit: query.limit } : {}),
    ...(query.refresh ? { refresh: true } : {}),
  };
}

export function normalizeFailoverHistoryQuery(query: FailoverHistoryQuery = {}): FailoverHistoryQuery {
  const pool = query.pool?.trim();
  const instance = query.instance?.trim();
  const device = query.device?.trim();
  return {
    ...(pool ? { pool } : {}),
    ...(instance ? { instance } : {}),
    ...(device ? { device } : {}),
    ...(query.room !== undefined ? { room: query.room } : {}),
    ...(query.limit !== undefined ? { limit: query.limit } : {}),
    ...(query.before !== undefined ? { before: query.before } : {}),
  };
}

export const queryKeys = {
  allStates: ["state"] as const,
  state: (room: number) => ["state", room] as const,
  /** Every task page: what a session moved from one task to another changes. */
  allTasks: ["task"] as const,
  task: (id: number) => ["task", id] as const,
  tasks: (query: TasksQuery) => ["tasks", query] as const,
  /** Every canonical thread list and detail query. */
  allThreads: ["threads"] as const,
  threads: (query: ThreadListQuery = {}) => ["threads", "list", query] as const,
  thread: (id: string | number) => ["threads", "one", String(id)] as const,
  threadDelegations: (id: string | number) => ["threads", "delegations", String(id)] as const,
  /** Space issues board projection (`GET /api/issues/board`). */
  allIssuesBoards: ["issuesBoard"] as const,
  issuesBoard: (spaceId: number | null | undefined, doneWindowDays = 14) => ["issuesBoard", spaceId ?? "all", doneWindowDays] as const,
  /** Canonical work-item finish-line detail (`GET /api/threads/{id}`). */
  workItemDetail: (threadId: number) => ["workItemDetail", threadId] as const,
  /** Every filtered Tasks list: what saving a view or a state change refreshes. */
  allTaskQueries: ["taskQuery"] as const,
  taskQuery: (request: TaskQueryRequest) => ["taskQuery", request] as const,
  /** Typed words read as a filter: at once by known words (`quick`), then by the assistant's model. */
  taskParse: (text: string, quick: boolean) => ["taskParse", text, quick] as const,
  facts: ["facts"] as const,
  /** The diary as the server has it, read after what waits on this phone is sent. */
  notes: ["notes"] as const,
  plugins: ["plugins"] as const,
  switches: ["switches"] as const,
  environments: ["environments"] as const,
  cloudVms: ["cloudVms"] as const,
  machines: ["machines"] as const,
  /** The machines without their history: names, and whether they take new work. */
  machineSummary: ["machines", "summary"] as const,
  /** The opensecond.ai account's machines, from its directory. */
  accountMachines: ["account", "machines"] as const,
  agents: ["agents"] as const,
  agent: (id: string) => ["agents", id] as const,
  agentInfo: (id: string) => ["agents", id, "info"] as const,
  agentBrain: (id: string) => ["agents", id, "brain"] as const,
  groupInfo: (room: number) => ["rooms", room, "info"] as const,
  allMentionCandidates: (room: number) => ["rooms", room, "mentionCandidates"] as const,
  mentionCandidates: (room: number, q = "") => ["rooms", room, "mentionCandidates", q.trim().toLowerCase()] as const,
  approvers: ["approvers"] as const,
  trustedRequesters: ["trustedRequesters"] as const,
  /** What the agent thinks with: the saved model provider, never its key. */
  agentProvider: ["agentProvider"] as const,
  /** Whether Focus is on, and how it stands now. */
  focusConfig: ["focusConfig"] as const,
  /** How the built-in services (Focus, Memory, Guided Setup) run: Ember Lite, on this device, your own model, or off. */
  builtinAi: ["builtinAi"] as const,
  /** The execution target page for `room` (`GET /api/rooms/{id}/target`). */
  roomTarget: (room: number) => ["roomTarget", room] as const,
  /** Every room target query. */
  allRoomTargets: ["roomTarget"] as const,
  /** Per-room model picker override page (`GET /api/rooms/{id}/picker`). */
  roomPicker: (room: number) => ["rooms", room, "picker"] as const,
  /** Pending scheduled messages for `room` (`GET /api/rooms/{id}/scheduled`). */
  roomScheduled: (room: number) => ["rooms", room, "scheduled"] as const,
  /** Per-room notification preferences (`GET /api/rooms/{id}/notifications`). */
  roomNotifications: (room: number) => ["roomNotifications", room] as const,
  /** Every room notifications query. */
  allRoomNotifications: ["roomNotifications"] as const,
  /** Full persisted tool trace for assistant message `id`. */
  messageTrace: (id: number) => ["messageTrace", id] as const,
  /** Every provider instance on every device, with its health (`GET /api/providers`). */
  providers: ["providers"] as const,
  /** Unified failover pools (`GET /api/pools`). */
  pools: ["pools"] as const,
  /** One failover pool (`GET /api/pools/{id}`). */
  pool: (id: string) => ["pools", id] as const,
  /** Every failover history query. */
  allFailoverHistory: ["failoverHistory"] as const,
  /** Failover timeline (`GET /api/pools/failover-history`). */
  failoverHistory: (query: FailoverHistoryQuery = {}) => ["failoverHistory", query] as const,
  /** Owner-synced provider preferences (`GET /api/providers/preferences`). */
  providerPreferences: ["providerPreferences"] as const,
  /** Every ACP Registry search query. */
  allAcpRegistry: ["acpRegistry"] as const,
  /** Host-compatible ACP Registry catalog (`GET /api/acp-registry`). */
  acpRegistry: (query: AcpRegistryQuery = {}) => ["acpRegistry", query] as const,
  /** Configured cross-provider compute policies (`GET /api/compute/policies`). */
  computePolicies: ["compute", "policies"] as const,
  /** Every approvals list and request: what an `approvals` event or a decision refreshes. */
  allApprovals: ["approvals"] as const,
  approvals: (query: ApprovalsQuery) => ["approvals", "list", query] as const,
  approval: (id: number) => ["approvals", "one", id] as const,
  /** A custom accent's tokens and contrast, nothing saved. */
  themePreview: (hex: string) => ["themePreview", hex] as const,
  transcript: (session: string, agent?: string) => ["transcript", session, agent ?? null] as const,
  folders: (machine: RunnerMachine, path?: string) => ["folders", machine, path ?? null] as const,
  branches: (machine: RunnerMachine, cwd: string) => ["branches", machine, cwd] as const,
  browserSession: (device: string) => ["browserSession", device] as const,
  /** A server file's text: a report's page, a note. */
  fileText: (path: string) => ["fileText", path] as const,
};
