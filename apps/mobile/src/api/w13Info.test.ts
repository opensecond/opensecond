import { describe, expect, it } from "vitest";
import type {
  AgentInfoResponse,
  GroupInfoResponse,
  GroupMemberMutationResponse,
  MentionCandidatesResponse,
  RoomPatchResponse,
} from "@/api";
import { fakeApi, json } from "@/test/fakes";

const GROUP_INFO: GroupInfoResponse = {
  room: 12,
  name: "Product Launch",
  spaceId: 2,
  spaceName: "Product",
  visibility: "private",
  kind: "ongoing",
  archived: false,
  starred: false,
  muted: false,
  groupBrief: "Ship Q2 launch assets.",
  leadAgentId: "maya",
  memberCount: 3,
  agentCount: 2,
  guestCount: 1,
  counts: { threads: 4, appsTools: 5, media: 8, pinned: 2 },
  notifications: {
    room: 12,
    notifications: { mode: "all", priority: "normal", sound: "ember", preview: "full" },
    effectiveMode: "all",
    updatedAt: "2026-12-24T04:00:00Z",
  },
  members: [
    {
      agentId: "maya",
      name: "Maya",
      role: "Chief of Staff",
      availabilityStatus: "active",
      homeSpaceId: 2,
      homeSpaceName: "Product",
      isGuest: false,
      isLead: true,
      joinedAt: "2026-12-01T00:00:00Z",
      mode: "listen",
      principalKind: "internal_specialist",
      scopeRole: "member",
      sharePastMessages: true,
    },
  ],
};

describe("W13 Group Info & Agent Info API endpoints", () => {
  it("calls all group info, brief patch, member mutation, and mention-candidates endpoints verbatim", async () => {
    const { server, api } = fakeApi();
    const mutation: GroupMemberMutationResponse = { group: GROUP_INFO, events: [] };
    const candidates: MentionCandidatesResponse = { room: 12, spaceId: 2, spaceName: "Product", inGroup: [], canAdd: [] };
    const patched: RoomPatchResponse = {
      id: 12,
      name: "Product Launch",
      kind: "ongoing",
      spaceId: 2,
      visibility: "private",
      archived: false,
      groupBrief: null,
      leadAgentId: "maya",
    };

    server.on("GET", "/api/rooms/12/info", () => json(200, GROUP_INFO));
    server.on("PATCH", "/api/rooms/12", () => json(200, patched));
    server.on("POST", "/api/rooms/12/members", () => json(200, mutation));
    server.on("PATCH", "/api/rooms/12/members/eli%2Fguest", () => json(200, mutation));
    server.on("DELETE", "/api/rooms/12/members/eli%2Fguest", () => json(200, mutation));
    server.on("GET", "/api/rooms/12/mention-candidates", () => json(200, candidates));

    expect(await api.scopes.groupInfo(12)).toEqual(GROUP_INFO);
    expect(await api.scopes.patchRoom(12, { groupBrief: null })).toEqual(patched);
    expect(
      await api.scopes.addMembers(12, {
        members: [{ agentId: "eli", mode: "listen", sharePastMessages: false }],
      }),
    ).toEqual(mutation);
    expect(await api.scopes.updateMember(12, "eli/guest", { mode: "mention", isLead: false, sharePastMessages: true })).toEqual(mutation);
    expect(await api.scopes.removeMember(12, "eli/guest")).toEqual(mutation);
    expect(await api.scopes.mentionCandidates(12, "  da  ")).toEqual(candidates);
    expect(await api.scopes.mentionCandidates(12, "   ")).toEqual(candidates);

    expect(server.to("/api/rooms/12")[0]?.body).toEqual({ groupBrief: null });
    expect(server.to("/api/rooms/12/members")[0]?.body).toEqual({
      members: [{ agentId: "eli", mode: "listen", sharePastMessages: false }],
    });
    expect(server.to("/api/rooms/12/members/eli%2Fguest").map((r) => r.method)).toEqual(["PATCH", "DELETE"]);
    const mentionCalls = server.to("/api/rooms/12/mention-candidates");
    expect(mentionCalls[0]?.url.searchParams.get("q")).toBe("da");
    expect(mentionCalls[1]?.url.searchParams.has("q")).toBe(false);
  });

  it("calls all agent info and add-to-group endpoints verbatim", async () => {
    const { server, api } = fakeApi();
    const info: AgentInfoResponse = {
      id: "theo",
      name: "Theo",
      role: "Architect",
      instructions: "Keep specs sharp.",
      active: true,
      availabilityStatus: "active",
      homeSpaceId: 2,
      homeSpaceName: "Product",
      principal: "owner",
      principalKind: "internal_specialist",
      notifications: "all",
      counts: { threads: 12, media: 48, memory: 142, starred: 4 },
      appsTools: { count: 5, items: [] },
      approvalsLimits: {
        summary: "Ask outward",
        pendingApprovals: 0,
        escalationPolicy: "one_hop",
        maxConcurrentThreads: 4,
        workerShell: false,
        exemptionsCount: 0,
      },
      modelCompute: { label: "Auto" },
      monthlyLimit: { brake: "ok", limitCents: 2500, periodMonth: "2026-12", reservedCents: 0, spentCents: 600, utilizationPct: 24 },
      groupsInCommon: [],
      availableGroups: [],
    };
    server.on("GET", "/api/agents/theo/info", () => json(200, info));
    server.on("PATCH", "/api/agents/theo/info", () => json(200, info));
    server.on("POST", "/api/agents/theo/groups", () => json(200, info));

    expect(await api.agents.info("theo")).toEqual(info);
    expect(await api.agents.updateInfo("theo", { role: "Staff Architect", monthlyLimitCents: null, notifications: "important" })).toEqual(
      info,
    );
    expect(await api.agents.addToGroup("theo", { room: 12, mode: "listen", sharePastMessages: true })).toEqual(info);

    expect(server.to("/api/agents/theo/info").map((r) => r.method)).toEqual(["GET", "PATCH"]);
    expect(server.to("/api/agents/theo/info")[1]?.body).toEqual({
      role: "Staff Architect",
      monthlyLimitCents: null,
      notifications: "important",
    });
    expect(server.to("/api/agents/theo/groups")[0]?.body).toEqual({ room: 12, mode: "listen", sharePastMessages: true });
  });
});
