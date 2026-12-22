import type { AttentionSurface } from "./sessions";

/** An agent in the state (`agents` in GET /api/state): a configured assistant with a room of its own. */
export interface AgentRow {
  /** A slug ("client-a"); "main" is the default agent. */
  id: string;
  name: string;
  /** Who it works for, a display name. */
  principal: string;
  /** Its own room. */
  room: number;
  /** A disabled agent's room takes no turns and its approvals aren't routed. */
  enabled: boolean;
  /** How many of its requests wait on an answer, the owner's or an approver's. */
  pendingApprovals: number;
  /** Canonical attention surface derived from the supervision tree. Absent on older servers. */
  surface?: AttentionSurface | null;
  /** Branch lead hosting the team drawer when tucked. Absent on older servers. */
  drawerLead?: string | null;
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

export interface AgentChange {
  name?: string;
  persona?: string | null;
  principal?: string;
  enabled?: boolean;
  workerShell?: boolean;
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
