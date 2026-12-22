import type { AttentionSurface } from "./sessions";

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

/** An agent in the state (`agents` in GET /api/state): a configured assistant with a room of its own. */
export interface AgentRow {
  /** A slug ("client-a"); "main" is the default agent. */
  id: string;
  name: string;
  /** Who it works for, a display name. */
  principal: string;
  /** Its own room (`null` for headless agents). */
  room: number | null;
  /** Its private top-level `direct` DM room (`null` when headless). */
  dmRoomId?: number | null;
  /** Maximum bounded Threads simultaneously `running` for this Agent. */
  maxConcurrentThreads?: number;
  /** Space this agent belongs to (`1` is Personal Space). Absent on older servers. */
  homeSpace?: number | null;
  /** Principal boundary (`internal_specialist` or `external_principal`). Absent on older servers. */
  principalKind?: string | null;
  /** A disabled agent's room takes no turns and its approvals aren't routed. */
  enabled: boolean;
  /** How many of its requests wait on an answer, the owner's or an approver's. */
  pendingApprovals: number;
  /** Canonical attention surface derived from the supervision tree. Absent on older servers. */
  surface?: AttentionSurface | null;
  /** Branch lead hosting the team drawer when tucked. Absent on older servers. */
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

/** An agent as GET /api/agents lists it. */
export interface Agent extends AgentRow {
  /** Its system prompt; none for the default agent. */
  persona?: string | null;
  /** The project it is scoped to. */
  project?: number | null;
  /** The most its approved spending may add up to in a month, in cents; none: no spending at all. */
  spendCapCents?: number | null;
  /** The cap's currency ("EUR"). */
  spendCurrency?: string | null;
}

/** GET /api/agents: every agent, the default agent first. */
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

export interface NewAgentRequest {
  id: string;
  name: string;
  principal: string;
  persona?: string | null;
  homeSpace?: number | null;
  principalKind?: string | null;
  enabled?: boolean;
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
