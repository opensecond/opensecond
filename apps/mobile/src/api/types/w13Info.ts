import type {
  AgentBrainView,
  AgentBrainWrite,
  AgentEscalationPolicy,
  AgentMode,
  AgentPrincipalKind,
  BudgetBrakeStatus,
  ChatMsg,
  ExternalConnection,
  NotificationMode,
  Policy,
  RoomNotificationPage,
  SpendCap,
} from "@opensecond/api-types";

/** Live availability status returned on Group Info and Agent Info payloads (PR #505). */
export type AgentAvailabilityStatus = "active" | "busy" | "idle" | "offline";

/** Kind of centered in-chat system event pill emitted on group channel changes. */
export type GroupEventKind =
  "member_added" | "member_removed" | "mode_changed" | "lead_changed" | "history_sharing_changed" | "brief_updated";

/** Structured payload for `MessageBlock` with `kind: "group_event"`. */
export interface GroupEventBlock {
  agentId?: string | null;
  agentName?: string | null;
  isGuest?: boolean;
  isLead?: boolean | null;
  kind: GroupEventKind;
  mode?: AgentMode | null;
  previousMode?: AgentMode | null;
  sharePastMessages?: boolean | null;
  text: string;
}

/** Summary counts displayed in the Group Info quick-action row. */
export interface GroupInfoCounts {
  appsTools: number;
  media: number;
  pinned: number;
  threads: number;
}

/** One agent member entry in `GroupInfoResponse`. */
export interface GroupMemberView {
  agentId: string;
  availabilityStatus: AgentAvailabilityStatus;
  avatar?: string | null;
  historyCutoffMessageId?: number | null;
  homeSpaceId: number;
  homeSpaceName: string;
  isGuest: boolean;
  isLead?: boolean;
  joinedAt: string;
  mode: AgentMode;
  name: string;
  principalKind: AgentPrincipalKind;
  role?: string | null;
  scopeRole: string;
  sharePastMessages: boolean;
}

/** `GET /api/rooms/{id}/info`: complete Group Info payload. */
export interface GroupInfoResponse {
  agentCount: number;
  archived: boolean;
  counts: GroupInfoCounts;
  externalConnections?: ExternalConnection[];
  groupBrief?: string | null;
  guestCount: number;
  kind: string;
  leadAgentId?: string | null;
  memberCount: number;
  members: GroupMemberView[];
  muted: boolean;
  name: string;
  notifications: RoomNotificationPage;
  room: number;
  spaceId: number;
  spaceName: string;
  starred: boolean;
  visibility: string;
}

/** Response returned after adding, updating, or removing group members. */
export interface GroupMemberMutationResponse {
  events?: ChatMsg[];
  group: GroupInfoResponse;
}

/** One member entry in `AddGroupMembersRequest`. */
export interface AddGroupMemberItem {
  agentId: string;
  isLead?: boolean | null;
  mode?: AgentMode | null;
  sharePastMessages?: boolean | null;
}

/** `POST /api/rooms/{id}/members`: add one or more agents (same-Space or cross-Space Guest). */
export interface AddGroupMembersRequest {
  agentId?: string | null;
  isLead?: boolean | null;
  members?: AddGroupMemberItem[];
  mode?: AgentMode | null;
  sharePastMessages?: boolean | null;
}

/** `PATCH /api/rooms/{id}/members/{agent_id}`: update mode, lead flag, and/or history sharing. */
export interface UpdateGroupMemberRequest {
  isLead?: boolean | null;
  mode?: AgentMode | null;
  sharePastMessages?: boolean | null;
}

/** One `@mention` candidate returned for a group channel. */
export interface RoomMentionCandidate {
  agentId: string;
  availabilityStatus: AgentAvailabilityStatus;
  avatar?: string | null;
  defaultSharePastMessages: boolean;
  homeSpaceId: number;
  homeSpaceName: string;
  isCrossSpaceGuest: boolean;
  isLead?: boolean;
  mode: AgentMode;
  name: string;
  principalKind: AgentPrincipalKind;
  role?: string | null;
}

/** `GET /api/rooms/{id}/mention-candidates`: grouped `@mention` suggestions for 1-tap add. */
export interface MentionCandidatesResponse {
  canAdd: RoomMentionCandidate[];
  inGroup: RoomMentionCandidate[];
  room: number;
  spaceId: number;
  spaceName: string;
}

/** Summary counts displayed on the Agent Info overview rows. */
export interface AgentInfoCounts {
  media: number;
  memory: number;
  starred: number;
  threads: number;
}

/** One connected app, MCP server, or channel entry summarized on Agent Info. */
export interface AgentAppToolSummary {
  connected: boolean;
  kind: string;
  name: string;
  subtitle?: string | null;
}

/** Summary of apps and tools available to an agent. */
export interface AgentAppsToolsSummary {
  count: number;
  items?: AgentAppToolSummary[];
}

/** Summary of an agent's approval policy and operational limits. */
export interface AgentApprovalsLimitsSummary {
  escalationPolicy: AgentEscalationPolicy;
  exemptionsCount: number;
  maxConcurrentThreads: number;
  pendingApprovals: number;
  policies?: Policy[];
  spendCap?: SpendCap | null;
  summary: string;
  workerShell: boolean;
}

/** Summary of an agent's model and compute configuration. */
export interface AgentModelComputeSummary {
  brain?: AgentBrainView | null;
  defaultModel?: string | null;
  defaultProvider?: string | null;
  label: string;
}

/** Monthly USD execution budget summary backed by the budget ledger. */
export interface AgentMonthlyLimitSummary {
  brake: BudgetBrakeStatus;
  limitCents?: number | null;
  periodMonth: string;
  remainingCents?: number | null;
  reservedCents: number;
  spentCents: number;
  utilizationPct?: number | null;
}

/** One group channel this agent participates in (Agent Info `Groups in common`). */
export interface AgentGroupMembership {
  isGuest: boolean;
  isLead?: boolean;
  joinedAt: string;
  memberCount: number;
  memberNames?: string[];
  mode: AgentMode;
  name: string;
  room: number;
  sharePastMessages: boolean;
  spaceId: number;
  spaceName: string;
}

/** Group channel the agent is not yet a member of (for `"Add to a group"`). */
export interface AvailableGroupSummary {
  defaultSharePastMessages: boolean;
  memberCount: number;
  name: string;
  room: number;
  spaceId: number;
  spaceName: string;
  wouldJoinAsGuest: boolean;
}

/** `GET /api/agents/{id}/info`: complete Agent Info payload. */
export interface AgentInfoResponse {
  active: boolean;
  approvalsLimits: AgentApprovalsLimitsSummary;
  appsTools: AgentAppsToolsSummary;
  availabilityStatus: AgentAvailabilityStatus;
  availableGroups?: AvailableGroupSummary[];
  counts: AgentInfoCounts;
  dmRoomId?: number | null;
  groupsInCommon?: AgentGroupMembership[];
  homeSpaceId: number;
  homeSpaceName: string;
  id: string;
  instructions?: string | null;
  modelCompute: AgentModelComputeSummary;
  monthlyLimit: AgentMonthlyLimitSummary;
  name: string;
  notifications: NotificationMode;
  principal: string;
  principalKind: AgentPrincipalKind;
  role?: string | null;
}

/** `PATCH /api/agents/{id}/info`: partial update for Agent Info controls. */
export interface AgentInfoUpdateRequest {
  active?: boolean | null;
  escalationPolicy?: AgentEscalationPolicy | null;
  instructions?: string | null;
  maxConcurrentThreads?: number | null;
  modelCompute?: AgentBrainWrite | null;
  monthlyLimitCents?: number | null;
  name?: string | null;
  notifications?: NotificationMode | null;
  policies?: Policy[] | null;
  role?: string | null;
  spendCap?: SpendCap | null;
  workerShell?: boolean | null;
}

/** `POST /api/agents/{id}/groups`: add an agent to a group channel from Agent Info. */
export interface AddAgentToGroupRequest {
  isLead?: boolean | null;
  mode?: AgentMode | null;
  room: number;
  sharePastMessages?: boolean | null;
}

/** `PATCH /api/rooms/{id}`: partial room update including editable `groupBrief` and `leadAgentId`. */
export interface RoomPatchRequest {
  archived?: boolean | null;
  description?: string | null;
  groupBrief?: string | null;
  leadAgentId?: string | null;
  name?: string | null;
  projectId?: number | null;
  spaceId?: number | null;
}

/** Response returned from `PATCH /api/rooms/{id}`. */
export interface RoomPatchResponse {
  archived: boolean;
  description?: string | null;
  groupBrief?: string | null;
  id: number;
  kind: string;
  leadAgentId?: string | null;
  name: string;
  projectId?: number | null;
  spaceId: number;
}
