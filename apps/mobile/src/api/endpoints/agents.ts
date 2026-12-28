import { createAgentsClient } from "@opensecond/client-api/endpoints/agents";
import type { OpenSecondHttp } from "../http";
import type { Agent, AgentBrainView } from "../types";
import { isMissingRoute } from "./spaces";

export function agentEndpoints(http: OpenSecondHttp) {
  const client = createAgentsClient(http);
  return {
    /** GET /api/agents: every agent, the default agent first. */
    list(signal?: AbortSignal): Promise<Agent[]> {
      return client.list({}, signal);
    },
    /** GET /api/agents/{id}: one agent with its channels, tools, accounts and policies. */
    get: client.get,
    /** GET /api/agents/{id}/dm: returns an agent's private `direct` DM room id, or null if none yet. */
    getDm: client.getDm,
    /** POST /api/agents/{id}/dm: lazily creates/opens a `direct` DM room (and optionally spins out a bounded Thread). */
    openDm: client.openDm,
    /** POST /api/agents: creates a configured agent. */
    create: client.create,
    /** DELETE /api/agents/{id}: removes a configured agent. */
    remove: client.delete,
    /** PATCH /api/agents/{id}: updates a configured agent's persona, enabled state, or settings. */
    update: client.update,
    /** PUT /api/agents/{id}/policies: replaces an agent's approval policies. */
    replacePolicies: client.replacePolicies,
    /** PATCH /api/agents/{id}/supervision: updates hierarchy, budget, visibility, and escalation policy. */
    updateSupervision: client.updateSupervision,
    /** POST /api/agents/{id}/supervision/action: runs pause, resume, escalate, takeover, or resolve. */
    supervisionAction: client.supervisionAction,
    /** GET /api/agents/{id}/brain: reads an agent's two-role model configuration; null on older servers. */
    async brain(id: string, signal?: AbortSignal): Promise<AgentBrainView | null> {
      try {
        return await client.getBrain(id, signal);
      } catch (error) {
        if (isMissingRoute(error)) return null;
        throw error;
      }
    },
    /** PUT /api/agents/{id}/brain: updates an agent's two-role model configuration. */
    setBrain: client.setBrain,
    /** GET /api/approvers: every external approver. */
    approvers: client.listApprovers,
    /** POST /api/approvers: creates an external approver. */
    createApprover: client.createApprover,
    /** PATCH /api/approvers/{id}: updates an external approver. */
    updateApprover: client.updateApprover,
    /** DELETE /api/approvers/{id}: deletes an unused external approver. */
    deleteApprover: client.deleteApprover,
    /** GET /api/trusted-requesters: every trusted requester. */
    trustedRequesters: client.getTrustedRequesters,
    /** PUT /api/trusted-requesters: replaces the trusted requesters list. */
    replaceTrustedRequesters: client.replaceTrustedRequesters,
    /** GET /api/agents/{id}/info: complete Agent Info payload. */
    info: client.getInfo,
    /** PATCH /api/agents/{id}/info: partial update for Agent Info controls. */
    updateInfo: client.updateInfo,
    /** POST /api/agents/{id}/groups: add an agent to a group channel from Agent Info. */
    addToGroup: client.addToGroup,
  };
}
