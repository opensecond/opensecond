import { MutationObserver, QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { fakeApi, json } from "@/test/fakes";
import { queryKeys } from "./query";

// The hooks read the app's own api; these run the same options on a stand-in server and a client of their own.
vi.mock("@/services", () => ({ api: {} }));
const { spaceKeys, spaceMutations, spaceQueries } = await import("./spaces");

const client = () => new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });

describe("the Apps screen's reads", () => {
  it("reads Local only, and null from a server without it", async () => {
    const { server, api } = fakeApi();
    const c = client();
    expect(await c.fetchQuery(spaceQueries.privacyIntake(api.spaces))).toBeNull();
    server.on("GET", "/api/privacy/intake", () => json(200, { localOnly: true }));
    c.clear();
    expect(await c.fetchQuery(spaceQueries.privacyIntake(api.spaces))).toEqual({ localOnly: true });
  });

  it("asks for one Space's accounts under its own key", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/connections", () => json(200, { connections: [] }));
    const options = spaceQueries.connections(api.spaces, 2);
    expect(options.queryKey).toEqual(spaceKeys.connections(2));
    await client().fetchQuery(options);
    expect(server.to("/api/connections")[0]!.url.searchParams.get("space")).toBe("2");
  });
});

describe("the privacy switches", () => {
  it("show Local only on at once, then keep the server's answer", async () => {
    const { server, api } = fakeApi();
    let answer: (r: Response) => void = () => undefined;
    server.on("PUT", "/api/privacy/intake", () => new Promise<Response>((resolve) => (answer = resolve)));
    server.on("GET", "/api/privacy/intake", () => json(200, { localOnly: true }));
    const c = client();
    c.setQueryData(spaceKeys.privacyIntake, { localOnly: false });
    const pending = new MutationObserver(c, spaceMutations.privacyIntake(c, api.spaces)).mutate({ localOnly: true });
    await vi.waitFor(() => expect(c.getQueryData(spaceKeys.privacyIntake)).toEqual({ localOnly: true }));
    answer(json(200, { localOnly: true }));
    await pending;
    expect(c.getQueryData(spaceKeys.privacyIntake)).toEqual({ localOnly: true });
  });

  it("put Local only back when the server says no", async () => {
    const { server, api } = fakeApi();
    server.on("PUT", "/api/privacy/intake", () => json(500, { error: "nope" }));
    const c = client();
    c.setQueryData(spaceKeys.privacyIntake, { localOnly: false });
    await expect(new MutationObserver(c, spaceMutations.privacyIntake(c, api.spaces)).mutate({ localOnly: true })).rejects.toThrow("nope");
    expect(c.getQueryData(spaceKeys.privacyIntake)).toEqual({ localOnly: false });
  });

  it("save the Spaces opted into external memory", async () => {
    const { server, api } = fakeApi();
    server.on("PUT", "/api/connections/inbound/memory", (r) => json(200, r.body));
    const c = client();
    await new MutationObserver(c, spaceMutations.externalMemory(c, api.spaces)).mutate({
      externalMemoryEnabled: true,
      allowedSpaces: [1, 3],
    });
    expect(server.to("/api/connections/inbound/memory")[0]!.body).toEqual({ externalMemoryEnabled: true, allowedSpaces: [1, 3] });
  });
});

describe("adding a shared teammate", () => {
  it("reads the state again so the teammate shows on the home list", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/teammates/import", () => json(201, { id: "scout", name: "Scout", room: 9 }));
    const c = client();
    const spy = vi.spyOn(c, "invalidateQueries");
    const teammate = await new MutationObserver(c, spaceMutations.importTeammate(c, api.spaces)).mutate({ slug: "scout" });
    expect(teammate.room).toBe(9);
    expect(spy).toHaveBeenCalledWith({ queryKey: queryKeys.allStates });
  });
});

describe("creating a Space", () => {
  it("appends the new Space to the cache and refreshes spaces and state", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/spaces", (r) =>
      json(201, { id: 4, name: (r.body as { name: string }).name, kind: "shared", personal: false, createdAt: "2026-12-25T10:00:00Z" }),
    );
    const c = client();
    c.setQueryData(spaceKeys.spaces, {
      spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" }],
    });
    const spy = vi.spyOn(c, "invalidateQueries");
    const created = await new MutationObserver(c, spaceMutations.createSpace(c, api.spaces)).mutate({ name: "Lab" });
    expect(created.id).toBe(4);
    expect((c.getQueryData(spaceKeys.spaces) as { spaces: { id: number }[] }).spaces.map((s) => s.id)).toEqual([1, 4]);
    expect(spy).toHaveBeenCalledWith({ queryKey: spaceKeys.spaces });
    expect(spy).toHaveBeenCalledWith({ queryKey: queryKeys.allStates });
  });
});
