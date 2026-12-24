import type {
  AddAgentToGroupRequest,
  Agent,
  AgentChange,
  AgentDmRequest,
  AgentDmResponse,
  AgentInfoResponse,
  AgentInfoUpdateRequest,
  AgentPage,
  AgentPermissions,
  AgentPermissionsRequest,
  AgentProvider,
  AgentSupervisionActionRequest,
  AgentSupervisionActionResponse,
  AgentSupervisionChange,
  AgentsPage,
  AgentsQuery,
  Approver,
  ApproversPage,
  ClaudeCliStatus,
  NewAgentRequest,
  PoliciesRequest,
  ProviderRequest,
  ProviderTest,
  TeammateImportRequest,
  TeammateImportResult,
  TrustedRequestersPage,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, enc } from "./types.ts";

export function createAgentsEndpoints(t: ApiTransport) {
  return {
    /** Adds a ready-made teammate by its name (`product-friend`); servers without teammates answer 404 or 405. */
    importTeammate(slug: string): Promise<TeammateImportResult> {
      return t.post<TeammateImportResult>("teammates/import", { slug } satisfies TeammateImportRequest, T30);
    },

    createAgent(request: NewAgentRequest): Promise<AgentPage> {
      return t.post<AgentPage>("agents", request);
    },

    deleteAgent(id: string): Promise<AgentsPage> {
      return t.del<AgentsPage>(`agents/${enc(id)}`);
    },

    async listAgents(queryOrSignal?: AgentsQuery | AbortSignal, maybeSignal?: AbortSignal): Promise<Agent[]> {
      const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
      const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
      const params = query
        ? {
            space: query.space,
            principalKind: query.principalKind,
            includeGuests: query.includeGuests,
            includeDisabled: query.includeDisabled,
          }
        : undefined;
      const page = await t.get<AgentsPage>("agents", params, signal);
      return page.agents;
    },

    getAgent(id: string, signal?: AbortSignal): Promise<AgentPage> {
      return t.get<AgentPage>(`agents/${enc(id)}`, undefined, { signal });
    },

    getAgentDm(id: string, signal?: AbortSignal): Promise<AgentDmResponse> {
      return t.get<AgentDmResponse>(`agents/${enc(id)}/dm`, undefined, { signal });
    },

    openAgentDm(id: string, request: AgentDmRequest = {}): Promise<AgentDmResponse> {
      return t.post<AgentDmResponse>(`agents/${enc(id)}/dm`, request);
    },

    updateAgent(id: string, change: AgentChange): Promise<AgentPage> {
      return t.patch<AgentPage>(`agents/${enc(id)}`, change);
    },

    replaceAgentPolicies(id: string, request: PoliciesRequest): Promise<AgentPage> {
      return t.put<AgentPage>(`agents/${enc(id)}/policies`, request);
    },

    updateAgentSupervision(id: string, change: AgentSupervisionChange): Promise<AgentPage> {
      return t.patch<AgentPage>(`agents/${enc(id)}/supervision`, change);
    },

    agentSupervisionAction(id: string, request: AgentSupervisionActionRequest): Promise<AgentSupervisionActionResponse> {
      return t.post<AgentSupervisionActionResponse>(`agents/${enc(id)}/supervision/action`, request);
    },

    async listApprovers(signal?: AbortSignal): Promise<Approver[]> {
      const page = await t.get<ApproversPage>("approvers", undefined, { signal });
      return page.approvers;
    },

    createApprover(approver: Approver): Promise<Approver> {
      return t.post<Approver>("approvers", approver);
    },

    async deleteApprover(id: string): Promise<Approver[]> {
      const page = await t.del<ApproversPage>(`approvers/${enc(id)}`);
      return page.approvers;
    },

    getTrustedRequesters(signal?: AbortSignal): Promise<TrustedRequestersPage> {
      return t.get<TrustedRequestersPage>("trusted-requesters", undefined, { signal });
    },

    replaceTrustedRequesters(request: TrustedRequestersPage): Promise<TrustedRequestersPage> {
      return t.put<TrustedRequestersPage>("trusted-requesters", request);
    },

    getClaudeCliStatus(query?: { binaryPath?: string; configDir?: string }, signal?: AbortSignal): Promise<ClaudeCliStatus> {
      const params: Record<string, string> = {};
      if (query?.binaryPath?.trim()) params.binaryPath = query.binaryPath.trim();
      if (query?.configDir?.trim()) params.configDir = query.configDir.trim();
      return t.get<ClaudeCliStatus>("agent/provider/claude", Object.keys(params).length > 0 ? params : undefined, {
        signal,
        timeoutMs: 15_000,
      });
    },

    getAgentProvider(signal?: AbortSignal): Promise<AgentProvider> {
      return t.get<AgentProvider>("agent/provider", undefined, { signal });
    },

    saveAgentProvider(request: ProviderRequest): Promise<AgentProvider> {
      return t.put<AgentProvider>("agent/provider", request, T30);
    },

    forgetAgentProvider(): Promise<AgentProvider> {
      return t.del<AgentProvider>("agent/provider");
    },

    testAgentProvider(request: ProviderRequest, timeoutMs = 30_000): Promise<ProviderTest> {
      return t.post<ProviderTest>("agent/provider/test", request, { timeoutMs });
    },

    getAgentPermissions(signal?: AbortSignal): Promise<AgentPermissions> {
      return t.get<AgentPermissions>("agent/permissions", undefined, { signal });
    },

    setAgentPermissions(request: AgentPermissionsRequest): Promise<AgentPermissions> {
      return t.put<AgentPermissions>("agent/permissions", request);
    },

    /** Complete Agent Info payload (`GET /api/agents/{id}/info`). */
    getAgentInfo(id: string, signal?: AbortSignal): Promise<AgentInfoResponse> {
      return t.get<AgentInfoResponse>(`agents/${enc(id)}/info`, undefined, { signal });
    },

    /** Partial update for Agent Info controls (`PATCH /api/agents/{id}/info`). */
    updateAgentInfo(id: string, request: AgentInfoUpdateRequest): Promise<AgentInfoResponse> {
      return t.patch<AgentInfoResponse>(`agents/${enc(id)}/info`, request);
    },

    /** Adds an agent to a group channel from Agent Info (`POST /api/agents/{id}/groups`). */
    addAgentToGroup(id: string, request: AddAgentToGroupRequest): Promise<AgentInfoResponse> {
      return t.post<AgentInfoResponse>(`agents/${enc(id)}/groups`, request);
    },
  };
}

export type AgentsEndpoints = ReturnType<typeof createAgentsEndpoints>;
