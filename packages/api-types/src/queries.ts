import type { components } from "./generated";

type AgentPrincipalKind = components["schemas"]["AgentPrincipalKind"];
type ApprovalState = components["schemas"]["ApprovalState"];
type ConnectionFlow = components["schemas"]["ConnectionFlow"];
type ConnectionView = components["schemas"]["ConnectionView"];
type DelegationState = components["schemas"]["DelegationState"];
type LabStage = components["schemas"]["LabStage"];
type MigrationPhase = components["schemas"]["MigrationPhase"];
type ProvisionProgressEvent = components["schemas"]["ProvisionProgressEvent"];
type ProvisionStage = components["schemas"]["ProvisionStage"];
type TaskStatus = components["schemas"]["TaskStatus"];

/** Plain action response; 500 responses return `{ error }` without `ok`. */
export interface Reply {
  ok?: boolean;
  error?: string;
}

export type Bytes = number;
export type ApnsEnv = "sandbox" | "production";
export type PushAddress = { token: string; platform: "android" } | { token: string; env: ApnsEnv };
export type EngineName = "acp" | "claude" | "codex" | "antigravity";

export interface Unauthorized {
  error?: string;
  signIn?: boolean;
}

/** Query parameter DTOs shared across client endpoint modules. */
export interface ApprovalsQuery {
  state?: ApprovalState;
  agent?: string;
}

export interface TasksQuery {
  q?: string;
  limit?: number;
  project?: number | "none";
  closed?: boolean;
  archived?: boolean;
  area?: number;
  status?: TaskStatus[];
  owner?: string;
  spaceId?: number;
  channelId?: number;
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

export interface FailoverHistoryQuery {
  pool?: string;
  instance?: string;
  device?: string;
  room?: number;
  limit?: number;
  before?: number;
}

export interface AcpRegistryQuery {
  q?: string;
  device?: string;
  limit?: number;
  refresh?: boolean;
}

export interface ConnectionsQuery {
  space?: number;
  kind?: string;
}

export interface ConnectionActivityQuery {
  before?: number;
}

export interface CatalogQuery {
  category?: string;
  q?: string;
  space?: number;
}

export interface SuggestionsQuery {
  space?: number;
}

export interface LabTraceQuery {
  stage?: LabStage;
  q?: string;
  anomalies?: boolean;
  unlabeled?: boolean;
  decisions?: boolean;
  message?: number;
  days?: number;
  limit?: number;
}

export interface MemoryObservationsQuery {
  kind?: string;
  limit?: number;
}

export interface MemoryProfileQuery {
  project?: string;
  spaceId?: number;
  persistSnapshot?: boolean;
}

export interface MemoryGroundingQuery {
  factId?: string;
  status?: string;
  limit?: number;
}

export interface MemoryRevisionsQuery {
  factId?: string;
  outcome?: string;
  limit?: number;
}

export type MemoryConceptLinkKind = "requires" | "solves" | "contrasts_with" | "part_of" | "extends" | (string & {});

export interface MemoryGraphQuery {
  spaceId?: number;
  conceptId?: string;
  maxHops?: number;
}

export type MemoryRetentionHealth = "new" | "solid" | "fading" | "due" | (string & {});
export type MemoryRetentionOutcome = "boost" | "easy" | "good" | "hard" | "again" | "ignore" | (string & {});

export interface MemoryRetentionQuery {
  spaceId?: number;
  belowThreshold?: boolean;
  health?: MemoryRetentionHealth;
  limit?: number;
}

export interface PerceiveDecisionsQuery {
  roomId?: number;
  limit?: number;
}

export interface ClaudeStatusQuery {
  binaryPath?: string;
  configDir?: string;
}

export interface WakeWindowQuery {
  days?: number;
  limit?: number;
}

export interface AgentsQuery {
  space?: number;
  principalKind?: AgentPrincipalKind;
  includeGuests?: boolean;
  includeDisabled?: boolean;
}

/** Open-string literal helpers narrowed beyond OpenAPI `string` fields. */
export type MomentKind = "trace" | "checkpoint" | "message" | "ask";
export type FocusExtractionMode = "auto_lite" | "perceive_local" | "custom_endpoint" | "llm_structured" | "manual_and_tasks_only";
export type FocusFrameStatus = "active" | "suspended" | "completed" | "archived";
export type FocusStepStatus = "todo" | "doing" | "done" | "blocked" | "skipped";
export type FocusFrameOrigin = "task" | "semantic" | "manual" | "legacy";
export type BriefingsDigestKind =
  "morning_brief" | "evening_wrap" | "nightly_preview" | "meeting_prep_preview" | "weekly_digest" | "report_digest";
export type BriefingsPrepStatus = "active" | "done" | "dismissed";
export type KnownNotificationMode = "all" | "important" | "muted";
export type KnownNotificationPriority = "passive" | "normal" | "time_sensitive";
export type KnownNotificationSound = "default" | "silent" | "chime" | "ember" | "pulse" | "glass" | "knock";
export type KnownNotificationPreview = "full" | "room_only" | "hidden";
export type KnownAgentPermissionMode = "full" | "web_and_tools" | "strict";
export type ScopeKind = "ongoing" | "direct" | "bounded";
export type ScopeVisibility = "public" | "private";
export type ChannelVisibility = "public" | "private";
export type ScopeRole = "member" | "thread_guest";
export type AgentMode = "active" | "listen" | "mention";
export type LanePolicy = "per_channel" | "per_agent";
export type CanonicalThreadGroup = "working" | "waiting" | "idle" | "resolved" | (string & {});
export type CanonicalThreadState = "running" | "waiting" | "ready" | "done" | "failed" | (string & {});
export type ConnectionState = "connected" | "needs_you" | "read_only" | "paused" | "asleep";
export type ConnectionEventKind =
  | "connection.changed"
  | "connection.removed"
  | "connection.flow"
  | "connection.auth_expired"
  | "connection.recovered"
  | "connection.routing_changed";
export type InboundScope = "mcp:read" | "mcp:tools" | "memory:read" | "memory:write" | (string & {});
export type InboundMemoryPermission = "off" | "read" | "read_write";
export type PerceiveBackendKind = "disabled" | "local_llama_cpp" | "hosted_http";
export type ThemePresetGroup = "quiet" | "modern" | "classic";

export interface RoomNotificationIconBadge {
  kind: "badge";
  glyph: string;
  color: string;
}

export interface RoomNotificationIconImage {
  kind: "image";
  path: string;
}

export interface RoomNotificationIconGeometry {
  kind: "geometry";
  shape: string;
  color?: string | null;
}

export interface PrivacyIntake {
  localOnly: boolean;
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

export interface GitWorktreeSnapshotDto {
  worktreePath: string;
  branch: string;
  baseSha: string;
  headSha: string;
  stagedFiles?: string[];
  unstagedDiffStat?: string;
  untrackedFiles?: string[];
}

export interface QuotaHitDto {
  kind: string;
  retryAfterMs?: number | null;
  resetAtMs?: number | null;
  message?: string;
}

export type McpAddResult = { kind: "ready"; connection: ConnectionView } | { kind: "sign_in"; flow: ConnectionFlow };

export interface TeammateImport {
  slug: string;
}

export interface TeammateImportRequest {
  slug: string;
}

export interface ImportedTeammate {
  id?: string | null;
  name?: string | null;
  room?: number | null;
}

export interface TeammateImportResult {
  teammate?: ImportedTeammate | null;
  existing?: boolean | null;
}

/** Shared terminal-state predicates for delegation, provisioning, and migration lifecycles. */
export function isDelegationTerminal(state: DelegationState): boolean {
  return state === "completed" || state === "failed" || state === "canceled";
}

export function isTerminalProvisionStage(stage: ProvisionStage): boolean {
  return stage === "ready" || stage === "failed";
}

export function isProvisionEventClosing(ev: ProvisionProgressEvent): boolean {
  return isTerminalProvisionStage(ev.stage) || ev.event.kind === "destroyed";
}

export function isTerminalMigrationPhase(phase: MigrationPhase): boolean {
  return phase === "completed" || phase === "failed" || phase === "rolled_back";
}
