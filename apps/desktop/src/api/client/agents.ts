import { createAgentsClient } from "@opensecond/client-api/endpoints/agents";
import type {
  Agent,
  AgentPermissions,
  AgentPermissionsRequest,
  AgentProvider,
  AgentsQuery,
  ClaudeCliStatus,
  ProviderRequest,
  ProviderTest,
  TeammateImportRequest,
  TeammateImportResult,
} from "../types.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import { T30 } from "./types.ts";

export function createAgentsEndpoints(t: ApiTransport) {
  const agents = createAgentsClient(toOpenSecondHttp(t));
  return {
    /** Adds a ready-made teammate by its name (`product-friend`); servers without teammates answer 404 or 405. */
    importTeammate(slug: string): Promise<TeammateImportResult> {
      return t.post<TeammateImportResult>("teammates/import", { slug } satisfies TeammateImportRequest, T30);
    },

    createAgent: agents.create,
    deleteAgent: agents.delete,

    listAgents(queryOrSignal?: AgentsQuery | AbortSignal, maybeSignal?: AbortSignal): Promise<Agent[]> {
      const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
      const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
      return agents.list(query, signal);
    },

    getAgent: agents.get,
    getAgentDm: agents.getDm,
    openAgentDm: agents.openDm,
    updateAgent: agents.update,
    replaceAgentPolicies: agents.replacePolicies,
    updateAgentSupervision: agents.updateSupervision,
    agentSupervisionAction: agents.supervisionAction,
    listApprovers: agents.listApprovers,
    createApprover: agents.createApprover,
    deleteApprover: agents.deleteApprover,
    getTrustedRequesters: agents.getTrustedRequesters,
    replaceTrustedRequesters: agents.replaceTrustedRequesters,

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
    getAgentInfo: agents.getInfo,
    /** Partial update for Agent Info controls (`PATCH /api/agents/{id}/info`). */
    updateAgentInfo: agents.updateInfo,
    /** Adds an agent to a group channel from Agent Info (`POST /api/agents/{id}/groups`). */
    addAgentToGroup: agents.addToGroup,
  };
}

export type AgentsEndpoints = ReturnType<typeof createAgentsEndpoints>;
