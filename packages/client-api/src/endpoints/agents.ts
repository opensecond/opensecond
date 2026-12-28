// License: PolyForm-Noncommercial-1.0.0

import type {
  AddAgentToGroupRequest,
  Agent,
  AgentBrainView,
  AgentBrainWrite,
  AgentChange,
  AgentDmRequest,
  AgentDmResponse,
  AgentInfoResponse,
  AgentInfoUpdateRequest,
  AgentPage,
  AgentSupervisionActionRequest,
  AgentSupervisionActionResponse,
  AgentSupervisionChange,
  AgentsPage,
  AgentsQuery,
  Approver,
  ApproverChange,
  ApproversPage,
  NewAgentRequest,
  PoliciesRequest,
  TrustedRequestersPage,
} from "@opensecond/api-types";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the agents, approvers, and trusted-requesters client helpers. */
export type AgentsHttp = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch" | "delete">;

/** Route for listing or creating configured agents (`GET` / `POST /api/agents`). */
export const AGENTS_PATH = "/api/agents";

/** Route for listing or creating external approvers (`GET` / `POST /api/approvers`). */
export const APPROVERS_PATH = "/api/approvers";

/** Route for reading or replacing trusted requesters (`GET` / `PUT /api/trusted-requesters`). */
export const TRUSTED_REQUESTERS_PATH = "/api/trusted-requesters";

/** Path helper for `GET` / `PATCH` / `DELETE /api/agents/{id}`. */
export function agentPath(id: string): string {
  return `${AGENTS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `GET` / `POST /api/agents/{id}/dm`. */
export function agentDmPath(id: string): string {
  return `${agentPath(id)}/dm`;
}

/** Path helper for `PUT /api/agents/{id}/policies`. */
export function agentPoliciesPath(id: string): string {
  return `${agentPath(id)}/policies`;
}

/** Path helper for `PATCH /api/agents/{id}/supervision`. */
export function agentSupervisionPath(id: string): string {
  return `${agentPath(id)}/supervision`;
}

/** Path helper for `POST /api/agents/{id}/supervision/action`. */
export function agentSupervisionActionPath(id: string): string {
  return `${agentSupervisionPath(id)}/action`;
}

/** Path helper for `GET` / `PUT /api/agents/{id}/brain`. */
export function agentBrainPath(id: string): string {
  return `${agentPath(id)}/brain`;
}

/** Path helper for `GET` / `PATCH /api/agents/{id}/info`. */
export function agentInfoPath(id: string): string {
  return `${agentPath(id)}/info`;
}

/** Path helper for `POST /api/agents/{id}/groups`. */
export function agentGroupsPath(id: string): string {
  return `${agentPath(id)}/groups`;
}

/** Path helper for `PATCH` / `DELETE /api/approvers/{id}`. */
export function approverPath(id: string): string {
  return `${APPROVERS_PATH}/${encodeURIComponent(id)}`;
}

function buildAgentsQuery(query: AgentsQuery): Query | undefined {
  const params: Query = {};
  if (query.space !== undefined) params.space = query.space;
  if (query.principalKind !== undefined) params.principalKind = query.principalKind;
  if (query.includeGuests !== undefined) params.includeGuests = query.includeGuests;
  if (query.includeDisabled !== undefined) params.includeDisabled = query.includeDisabled;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering agents, approvers, and trusted requesters endpoints. */
export function createAgentsClient(http: AgentsHttp) {
  const listPage = (query: AgentsQuery = {}, signal?: AbortSignal): Promise<AgentsPage> =>
    http.get<AgentsPage>(AGENTS_PATH, buildAgentsQuery(query), signal ? { signal } : undefined);

  return {
    /** GET /api/agents: returns the raw `AgentsPage` envelope. */
    listPage,
    /** GET /api/agents: every agent matching `query`, the default agent first. */
    list: async (query: AgentsQuery = {}, signal?: AbortSignal): Promise<Agent[]> => (await listPage(query, signal)).agents,
    /** POST /api/agents: creates a configured agent. */
    create: (request: NewAgentRequest): Promise<AgentPage> => http.post<AgentPage>(AGENTS_PATH, request),
    /** GET /api/agents/{id}: reads one agent with its channels, tools, accounts, and policies. */
    get: (id: string, signal?: AbortSignal): Promise<AgentPage> =>
      http.get<AgentPage>(agentPath(id), undefined, signal ? { signal } : undefined),
    /** PATCH /api/agents/{id}: updates a configured agent's persona, enabled state, or settings. */
    update: (id: string, change: AgentChange): Promise<AgentPage> => http.patch<AgentPage>(agentPath(id), change),
    /** DELETE /api/agents/{id}: removes a configured agent. */
    delete: (id: string): Promise<AgentsPage> => http.delete<AgentsPage>(agentPath(id)),
    /** GET /api/agents/{id}/dm: returns an agent's private `direct` DM room id, or null if none yet. */
    getDm: (id: string, signal?: AbortSignal): Promise<AgentDmResponse> =>
      http.get<AgentDmResponse>(agentDmPath(id), undefined, signal ? { signal } : undefined),
    /** POST /api/agents/{id}/dm: lazily creates/opens a `direct` DM room (and optionally spins out a bounded Thread). */
    openDm: (id: string, request: AgentDmRequest = {}): Promise<AgentDmResponse> => http.post<AgentDmResponse>(agentDmPath(id), request),
    /** PUT /api/agents/{id}/policies: replaces an agent's approval policies. */
    replacePolicies: (id: string, request: PoliciesRequest): Promise<AgentPage> => http.put<AgentPage>(agentPoliciesPath(id), request),
    /** PATCH /api/agents/{id}/supervision: updates hierarchy, budget, visibility, and escalation policy. */
    updateSupervision: (id: string, change: AgentSupervisionChange): Promise<AgentPage> =>
      http.patch<AgentPage>(agentSupervisionPath(id), change),
    /** POST /api/agents/{id}/supervision/action: runs pause, resume, escalate, takeover, or resolve. */
    supervisionAction: (id: string, request: AgentSupervisionActionRequest): Promise<AgentSupervisionActionResponse> =>
      http.post<AgentSupervisionActionResponse>(agentSupervisionActionPath(id), request),
    /** GET /api/agents/{id}/brain: reads an agent's two-role model configuration. */
    getBrain: (id: string, signal?: AbortSignal): Promise<AgentBrainView> =>
      http.get<AgentBrainView>(agentBrainPath(id), undefined, signal ? { signal } : undefined),
    /** PUT /api/agents/{id}/brain: updates an agent's two-role model configuration. */
    setBrain: (id: string, body: AgentBrainWrite): Promise<AgentBrainView> => http.put<AgentBrainView>(agentBrainPath(id), body),
    /** GET /api/agents/{id}/info: complete Agent Info payload. */
    getInfo: (id: string, signal?: AbortSignal): Promise<AgentInfoResponse> =>
      http.get<AgentInfoResponse>(agentInfoPath(id), undefined, signal ? { signal } : undefined),
    /** PATCH /api/agents/{id}/info: partial update for Agent Info controls. */
    updateInfo: (id: string, request: AgentInfoUpdateRequest): Promise<AgentInfoResponse> =>
      http.patch<AgentInfoResponse>(agentInfoPath(id), request),
    /** POST /api/agents/{id}/groups: adds an agent to a group channel from Agent Info. */
    addToGroup: (id: string, request: AddAgentToGroupRequest): Promise<AgentInfoResponse> =>
      http.post<AgentInfoResponse>(agentGroupsPath(id), request),
    /** GET /api/approvers: lists every external approver. */
    listApprovers: async (signal?: AbortSignal): Promise<Approver[]> =>
      (await http.get<ApproversPage>(APPROVERS_PATH, undefined, signal ? { signal } : undefined)).approvers,
    /** POST /api/approvers: creates an external approver. */
    createApprover: (approver: Approver): Promise<Approver> => http.post<Approver>(APPROVERS_PATH, approver),
    /** PATCH /api/approvers/{id}: updates an external approver. */
    updateApprover: (id: string, change: ApproverChange): Promise<Approver> => http.patch<Approver>(approverPath(id), change),
    /** DELETE /api/approvers/{id}: deletes an unused external approver. */
    deleteApprover: async (id: string): Promise<Approver[]> => (await http.delete<ApproversPage>(approverPath(id))).approvers,
    /** GET /api/trusted-requesters: reads every trusted requester. */
    getTrustedRequesters: (signal?: AbortSignal): Promise<TrustedRequestersPage> =>
      http.get<TrustedRequestersPage>(TRUSTED_REQUESTERS_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/trusted-requesters: replaces the trusted requesters list. */
    replaceTrustedRequesters: (request: TrustedRequestersPage): Promise<TrustedRequestersPage> =>
      http.put<TrustedRequestersPage>(TRUSTED_REQUESTERS_PATH, request),
  };
}

export type AgentsClient = ReturnType<typeof createAgentsClient>;
