import { createScopesClient, SCOPES_UNSUPPORTED } from "@opensecond/client-api/endpoints/scopes";
import type { OpenSecondHttp } from "../http";

export { SCOPES_UNSUPPORTED };

/** Channels, their Agents, stars and the people from outside a Space let into them. */
export function scopeEndpoints(http: OpenSecondHttp) {
  const client = createScopesClient(http);
  return {
    /** POST /api/channels: a new `#` public or lock private Channel with its first Agents. */
    createChannel: client.createChannel,
    /** GET /api/rooms/{id}/scope: a room as a Scope. */
    get: client.getScope,
    /** PUT /api/rooms/{id}/agents: the whole roster, each Agent with its mode. */
    setRoster: client.setAgents,
    /** PUT /api/rooms/{id}/star: list it under Starred. */
    star: client.star,
    /** DELETE /api/rooms/{id}/star. */
    unstar: client.unstar,
    /** POST /api/rooms/{id}/external: let someone from outside the Space in (a guest in a Thread or Task by default). */
    addExternal: client.addExternal,
    /** DELETE /api/external/{id}: take an external connection back. */
    revokeExternal: client.revokeExternal,
    /** DELETE /api/rooms/{id}: permanently delete a channel and its bounded child threads. */
    deleteRoom: client.deleteRoom,
    /** PATCH /api/rooms/{id}: update room metadata including editable `groupBrief` and `leadAgentId`. */
    patchRoom: client.patchRoom,
    /** GET /api/rooms/{id}/info: complete Group Info payload for a channel. */
    groupInfo: client.getGroupInfo,
    /** POST /api/rooms/{id}/members: add one or more agents (same-Space or cross-Space Guest). */
    addMembers: client.addMembers,
    /** PATCH /api/rooms/{id}/members/{agent_id}: update canonical mode, lead flag, or history sharing. */
    updateMember: client.updateMember,
    /** DELETE /api/rooms/{id}/members/{agent_id}: remove an agent member from a group channel. */
    removeMember: client.removeMember,
    /** GET /api/rooms/{id}/mention-candidates: grouped `@mention` candidates for 1-tap add. */
    mentionCandidates: client.getMentionCandidates,
  };
}
