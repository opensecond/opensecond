// @vitest-environment node
import { describe, expect, it } from "vitest";
import { OpenSecondApiClient } from "./client.ts";

function urlOf(input: RequestInfo | URL): URL {
  if (typeof input === "string") return new URL(input);
  if (input instanceof URL) return input;
  return new URL(input.url);
}

describe("OpenSecondApiClient W13 endpoints", () => {
  it("matches every PR #505 room, member, mention-candidate, and agent info route verbatim", async () => {
    const calls: Array<{ method: string; path: string; q: string | null; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok",
      fetchImpl: (input, init) => {
        const u = urlOf(input);
        calls.push({
          method: init?.method ?? "GET",
          path: u.pathname,
          q: u.searchParams.get("q"),
          body: typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined,
        });
        return Promise.resolve(new Response("{}", { status: 200, headers: { "Content-Type": "application/json" } }));
      },
    });

    await client.patchRoom(7, { groupBrief: "Launch brief" });
    await client.getGroupInfo(7);
    await client.addGroupMembers(7, { agentId: "eli", mode: "listen", sharePastMessages: false });
    await client.updateGroupMember(7, "eli/guest", { mode: "mention", isLead: true, sharePastMessages: true });
    await client.removeGroupMember(7, "eli/guest");
    await client.getMentionCandidates(7, "  nora ");
    await client.getMentionCandidates(7, "");
    await client.getAgentInfo("theo");
    await client.updateAgentInfo("theo", { role: null, active: false, monthlyLimitCents: 5000 });
    await client.addAgentToGroup("theo", { room: 7, mode: "listen", sharePastMessages: true });

    expect(calls).toEqual([
      { method: "PATCH", path: "/api/rooms/7", q: null, body: { groupBrief: "Launch brief" } },
      { method: "GET", path: "/api/rooms/7/info", q: null, body: undefined },
      {
        method: "POST",
        path: "/api/rooms/7/members",
        q: null,
        body: { agentId: "eli", mode: "listen", sharePastMessages: false },
      },
      {
        method: "PATCH",
        path: "/api/rooms/7/members/eli%2Fguest",
        q: null,
        body: { mode: "mention", isLead: true, sharePastMessages: true },
      },
      { method: "DELETE", path: "/api/rooms/7/members/eli%2Fguest", q: null, body: undefined },
      { method: "GET", path: "/api/rooms/7/mention-candidates", q: "nora", body: undefined },
      { method: "GET", path: "/api/rooms/7/mention-candidates", q: null, body: undefined },
      { method: "GET", path: "/api/agents/theo/info", q: null, body: undefined },
      {
        method: "PATCH",
        path: "/api/agents/theo/info",
        q: null,
        body: { role: null, active: false, monthlyLimitCents: 5000 },
      },
      {
        method: "POST",
        path: "/api/agents/theo/groups",
        q: null,
        body: { room: 7, mode: "listen", sharePastMessages: true },
      },
    ]);
  });
});
