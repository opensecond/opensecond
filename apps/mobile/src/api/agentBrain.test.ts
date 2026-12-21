import { describe, expect, it } from "vitest";
import { hasFeature } from "./compat";
import { createApi } from "./index";
import type { Fetch } from "./fetch";
import { OpenSecondHttp } from "./http";

function fakeClient(handler: (url: string, init: RequestInit | undefined) => Response) {
  const calls: { url: string; method: string; body: unknown }[] = [];
  const fetchImpl: Fetch = async (input, init) => {
    const url = typeof input === "string" ? input : String(input);
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    calls.push({ url, method: init?.method ?? "GET", body });
    return handler(url, init);
  };
  const http = new OpenSecondHttp({
    baseUrl: () => "http://localhost:8080",
    fetch: fetchImpl,
    auth: {
      accessToken: async () => "test-token",
      currentAccess: () => "test-token",
      noteResponse: () => undefined,
    },
  });
  return { api: createApi(http), calls };
}

describe("agent brain endpoints", () => {
  it("recognizes agent_brain_roles capability", () => {
    expect(hasFeature({ features: ["agent_brain_roles"] }, "agent_brain_roles")).toBe(true);
    expect(hasFeature({ features: [] }, "agent_brain_roles")).toBe(false);
  });

  it("reads and updates two-role brain settings with strictProvider and lowEffortEvents", async () => {
    const { api, calls } = fakeClient((url, init) => {
      expect(url).toBe("http://localhost:8080/api/agents/main/brain");
      if (init?.method === "PUT") {
        return new Response(
          JSON.stringify({
            agentId: "main",
            primary: {
              device: "linux-studio",
              instanceId: "acp",
              driver: "acp",
              continuationFamily: "acp:acp",
              model: "gemini-4-helium",
            },
            options: { effort: "medium" },
            work: {
              device: "linux-studio",
              instanceId: "acp",
              driver: "acp",
              continuationFamily: "acp:acp",
              model: "gemini-4-neon",
            },
            workOptions: { effort: "high" },
            lowEffortEvents: true,
            strictProvider: true,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(
        JSON.stringify({
          agentId: "main",
          options: { effort: "medium" },
          lowEffortEvents: false,
          strictProvider: false,
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });

    const initial = await api.agents.brain("main");
    expect(initial?.agentId).toBe("main");
    expect(initial?.lowEffortEvents).toBe(false);

    const saved = await api.agents.setBrain("main", {
      primary: {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-4-helium",
      },
      options: { effort: "medium" },
      work: {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-4-neon",
      },
      workOptions: { effort: "high" },
      lowEffortEvents: true,
      strictProvider: true,
    });
    expect(saved.work?.model).toBe("gemini-4-neon");
    expect(saved.workOptions?.effort).toBe("high");
    expect(saved.lowEffortEvents).toBe(true);
    expect(saved.strictProvider).toBe(true);
    expect(calls.map((c) => c.method)).toEqual(["GET", "PUT"]);
    expect(calls[1]?.body).toMatchObject({
      lowEffortEvents: true,
      strictProvider: true,
      workOptions: { effort: "high" },
    });
  });

  it("returns null on older servers missing /api/agents/{id}/brain", async () => {
    for (const status of [404, 405]) {
      const { api } = fakeClient(
        () => new Response(JSON.stringify({ error: "not found" }), { status, headers: { "content-type": "application/json" } }),
      );
      expect(await api.agents.brain("main")).toBeNull();
    }
  });
});
