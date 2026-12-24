import type { OpenSecondHttp } from "../http";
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
  Approver,
  ApproverChange,
  ApproversPage,
  NewAgentRequest,
  PoliciesRequest,
  TrustedRequestersPage,
} from "../types";
import { isMissingRoute } from "./spaces";

export function agentEndpoints(http: OpenSecondHttp) {
  return {
    /** GET /api/agents: every agent, the default agent first. */
    async list(signal?: AbortSignal): Promise<Agent[]> {
      const page = await http.get<AgentsPage>("/api/agents", undefined, { signal });
      return page.agents;
    },
    /** GET /api/agents/{id}: one agent with its channels, tools, accounts and policies. */
    get(id: string, signal?: AbortSignal): Promise<AgentPage> {
      return http.get<AgentPage>(`/api/agents/${encodeURIComponent(id)}`, undefined, { signal });
    },
    /** GET /api/agents/{id}/dm: returns an agent's private `direct` DM room id, or null if none yet. */
    getDm(id: string, signal?: AbortSignal): Promise<AgentDmResponse> {
      return http.get<AgentDmResponse>(`/api/agents/${encodeURIComponent(id)}/dm`, undefined, { signal });
    },
    /** POST /api/agents/{id}/dm: lazily creates/opens a `direct` DM room (and optionally spins out a bounded Thread). */
    openDm(id: string, request: AgentDmRequest = {}): Promise<AgentDmResponse> {
      return http.post<AgentDmResponse>(`/api/agents/${encodeURIComponent(id)}/dm`, request);
    },
    /** POST /api/agents: creates a configured agent. */
    create(request: NewAgentRequest): Promise<AgentPage> {
      return http.post<AgentPage>("/api/agents", request);
    },
    /** DELETE /api/agents/{id}: removes a configured agent. */
    remove(id: string): Promise<AgentsPage> {
      return http.delete<AgentsPage>(`/api/agents/${encodeURIComponent(id)}`);
    },
    /** PATCH /api/agents/{id}: updates a configured agent's persona, enabled state, or settings. */
    update(id: string, change: AgentChange): Promise<AgentPage> {
      return http.patch<AgentPage>(`/api/agents/${encodeURIComponent(id)}`, change);
    },
    /** PUT /api/agents/{id}/policies: replaces an agent's approval policies. */
    replacePolicies(id: string, request: PoliciesRequest): Promise<AgentPage> {
      return http.put<AgentPage>(`/api/agents/${encodeURIComponent(id)}/policies`, request);
    },
    /** PATCH /api/agents/{id}/supervision: updates hierarchy, budget, visibility, and escalation policy. */
    updateSupervision(id: string, change: AgentSupervisionChange): Promise<AgentPage> {
      return http.patch<AgentPage>(`/api/agents/${encodeURIComponent(id)}/supervision`, change);
    },
    /** POST /api/agents/{id}/supervision/action: runs pause, resume, escalate, takeover, or resolve. */
    supervisionAction(id: string, request: AgentSupervisionActionRequest): Promise<AgentSupervisionActionResponse> {
      return http.post<AgentSupervisionActionResponse>(`/api/agents/${encodeURIComponent(id)}/supervision/action`, request);
    },
    /** GET /api/agents/{id}/brain: reads an agent's two-role model configuration; null on older servers. */
    async brain(id: string, signal?: AbortSignal): Promise<AgentBrainView | null> {
      try {
        return await http.get<AgentBrainView>(`/api/agents/${encodeURIComponent(id)}/brain`, undefined, { signal });
      } catch (error) {
        if (isMissingRoute(error)) return null;
        throw error;
      }
    },
    /** PUT /api/agents/{id}/brain: updates an agent's two-role model configuration. */
    setBrain(id: string, body: AgentBrainWrite): Promise<AgentBrainView> {
      return http.put<AgentBrainView>(`/api/agents/${encodeURIComponent(id)}/brain`, body);
    },
    /** GET /api/approvers: every external approver. */
    async approvers(signal?: AbortSignal): Promise<Approver[]> {
      const page = await http.get<ApproversPage>("/api/approvers", undefined, { signal });
      return page.approvers;
    },
    /** POST /api/approvers: creates an external approver. */
    createApprover(approver: Approver): Promise<Approver> {
      return http.post<Approver>("/api/approvers", approver);
    },
    /** PATCH /api/approvers/{id}: updates an external approver. */
    updateApprover(id: string, change: ApproverChange): Promise<Approver> {
      return http.patch<Approver>(`/api/approvers/${encodeURIComponent(id)}`, change);
    },
    /** DELETE /api/approvers/{id}: deletes an unused external approver. */
    async deleteApprover(id: string): Promise<Approver[]> {
      const page = await http.delete<ApproversPage>(`/api/approvers/${encodeURIComponent(id)}`);
      return page.approvers;
    },
    /** GET /api/trusted-requesters: every trusted requester. */
    trustedRequesters(signal?: AbortSignal): Promise<TrustedRequestersPage> {
      return http.get<TrustedRequestersPage>("/api/trusted-requesters", undefined, { signal });
    },
    /** PUT /api/trusted-requesters: replaces the trusted requesters list. */
    replaceTrustedRequesters(request: TrustedRequestersPage): Promise<TrustedRequestersPage> {
      return http.put<TrustedRequestersPage>("/api/trusted-requesters", request);
    },
    /** GET /api/agents/{id}/info: complete Agent Info payload. */
    info(id: string, signal?: AbortSignal): Promise<AgentInfoResponse> {
      return http.get<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/info`, undefined, { signal });
    },
    /** PATCH /api/agents/{id}/info: partial update for Agent Info controls. */
    updateInfo(id: string, request: AgentInfoUpdateRequest): Promise<AgentInfoResponse> {
      return http.patch<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/info`, request);
    },
    /** POST /api/agents/{id}/groups: add an agent to a group channel from Agent Info. */
    addToGroup(id: string, request: AddAgentToGroupRequest): Promise<AgentInfoResponse> {
      return http.post<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/groups`, request);
    },
  };
}
