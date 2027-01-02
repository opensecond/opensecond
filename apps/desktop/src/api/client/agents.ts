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
import { loadAgentsDomainApi } from "./agentsApiLazy.ts";
import type { DesktopAgentsApi } from "./agentsApiRuntime.ts";
import type { ApiTransport } from "./transport.ts";
import { T30 } from "./types.ts";

export function createAgentsEndpoints(t: ApiTransport) {
  const call =
    <K extends keyof DesktopAgentsApi>(key: K) =>
    async (...args: Parameters<DesktopAgentsApi[K]>): Promise<Awaited<ReturnType<DesktopAgentsApi[K]>>> => {
      const api = await loadAgentsDomainApi(t);
      return (api[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<DesktopAgentsApi[K]>>;
    };

  return {
    /** Adds a ready-made teammate by its name (`product-friend`); servers without teammates answer 404 or 405. */
    importTeammate(slug: string): Promise<TeammateImportResult> {
      return t.post<TeammateImportResult>("teammates/import", { slug } satisfies TeammateImportRequest, T30);
    },

    createAgent: call("create"),
    deleteAgent: call("delete"),

    async listAgents(queryOrSignal?: AgentsQuery | AbortSignal, maybeSignal?: AbortSignal): Promise<Agent[]> {
      const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
      const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
      const api = await loadAgentsDomainApi(t);
      return api.list(query, signal);
    },

    getAgent: call("get"),
    getAgentDm: call("getDm"),
    openAgentDm: call("openDm"),
    updateAgent: call("update"),
    replaceAgentPolicies: call("replacePolicies"),
    updateAgentSupervision: call("updateSupervision"),
    agentSupervisionAction: call("supervisionAction"),
    listApprovers: call("listApprovers"),
    createApprover: call("createApprover"),
    deleteApprover: call("deleteApprover"),
    getTrustedRequesters: call("getTrustedRequesters"),
    replaceTrustedRequesters: call("replaceTrustedRequesters"),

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
    getAgentInfo: call("getInfo"),
    /** Partial update for Agent Info controls (`PATCH /api/agents/{id}/info`). */
    updateAgentInfo: call("updateInfo"),
    /** Adds an agent to a group channel from Agent Info (`POST /api/agents/{id}/groups`). */
    addAgentToGroup: call("addToGroup"),
  };
}

export type AgentsEndpoints = ReturnType<typeof createAgentsEndpoints>;
