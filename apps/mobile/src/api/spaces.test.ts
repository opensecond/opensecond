import { describe, expect, it } from "vitest";
import { IMPORT_UNSUPPORTED, SPACES_CREATE_UNSUPPORTED, type ConnectionView } from "@/api";
import { fakeApi, json } from "@/test/fakes";

const slack = (id: string, account: string, spaces: number[]): ConnectionView => ({
  id,
  kind: "app",
  connector: "slack",
  label: "Slack",
  account,
  spaces,
  state: "connected",
  auth: "connected",
  actionsThisWeek: 0,
  groups: [],
});

describe("Spaces' and Apps' endpoints", () => {
  it("lists the Spaces, and every app account or one Space's", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/spaces", () => json(200, { spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true }] }));
    server.on("GET", "/api/connections", () => json(200, { connections: [slack("slack:a", "acme", [1])], kpis: {} }));
    expect((await api.spaces.list())?.spaces.map((s) => s.name)).toEqual(["Personal"]);
    expect((await api.spaces.connections())?.connections).toHaveLength(1);
    await api.spaces.connections({ space: 2, kind: "app" });
    expect(server.to("/api/connections").map((r) => r.url.search)).toEqual(["", "?space=2&kind=app"]);
  });

  it("reads the catalog of everything there is to connect", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/connections/catalog", () => json(200, { space: 1, categories: [], entries: [{ id: "gmail" }] }));
    expect((await api.spaces.catalog())?.entries.map((e) => e.id)).toEqual(["gmail"]);
  });

  it("answers null, not an error, where the server is a version behind", async () => {
    const { api } = fakeApi();
    expect(await api.spaces.list()).toBeNull();
    expect(await api.spaces.connections()).toBeNull();
    expect(await api.spaces.catalog()).toBeNull();
    expect(await api.spaces.privacyIntake()).toBeNull();
    expect(await api.spaces.externalMemory()).toBeNull();
  });

  it("still fails on a real error", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/privacy/intake", () => json(500, { error: "database is locked" }));
    await expect(api.spaces.privacyIntake()).rejects.toThrow("database is locked");
  });
});

describe("Local only and external memory", () => {
  it("reads and turns on Local only at /api/privacy/intake", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/privacy/intake", () => json(200, { localOnly: false }));
    server.on("PUT", "/api/privacy/intake", (r) => json(200, r.body));
    expect(await api.spaces.privacyIntake()).toEqual({ localOnly: false });
    expect(await api.spaces.setPrivacyIntake({ localOnly: true })).toEqual({ localOnly: true });
    expect(server.to("/api/privacy/intake")[1]).toMatchObject({ method: "PUT", body: { localOnly: true } });
  });

  it("opts a Space into external memory", async () => {
    const { server, api } = fakeApi();
    server.on("PUT", "/api/connections/inbound/memory", (r) => json(200, r.body));
    const after = await api.spaces.setExternalMemory({ externalMemoryEnabled: true, allowedSpaces: [2] });
    expect(after).toEqual({ externalMemoryEnabled: true, allowedSpaces: [2] });
  });
});

describe("importing a teammate", () => {
  it("posts its slug and answers with the teammate that joined", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/teammates/import", () => json(201, { id: "scout", name: "Scout", room: 12 }));
    expect(await api.spaces.importTeammate({ slug: "scout" })).toEqual({ id: "scout", name: "Scout", room: 12 });
    expect(server.to("/api/teammates/import")[0]!.body).toEqual({ slug: "scout" });
  });

  it("says in words when the server can't add shared teammates yet", async () => {
    const { api } = fakeApi();
    await expect(api.spaces.importTeammate({ slug: "scout" })).rejects.toThrow(IMPORT_UNSUPPORTED);
  });
});

describe("creating a Space", () => {
  it("posts the new Space and returns it", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/spaces", (r) =>
      json(201, { id: 3, name: (r.body as { name: string }).name, kind: "shared", personal: false, createdAt: "2026-12-25T10:00:00Z" }),
    );
    const created = await api.spaces.create({ name: "Side Project" });
    expect(created).toMatchObject({ id: 3, name: "Side Project", kind: "shared", personal: false });
    expect(server.to("/api/spaces")[0]!.body).toEqual({ name: "Side Project" });
  });

  it("says in words when the server cannot create Spaces yet", async () => {
    const { api } = fakeApi();
    await expect(api.spaces.create({ name: "Side Project" })).rejects.toThrow(SPACES_CREATE_UNSUPPORTED);
  });
});

describe("Space compute grants and connection patching", () => {
  it("reads Space compute config and returns null from older servers", async () => {
    const { server, api } = fakeApi();
    expect(await api.spaces.compute(1)).toBeNull();
    server.on("GET", "/api/spaces/2/compute", () =>
      json(200, {
        spaceId: 2,
        grants: [{ device: "server", instanceId: "work" }],
        effectiveGrants: [{ device: "server", instanceId: "work" }],
        explicitGrants: true,
        workerPolicies: {},
      }),
    );
    const view = await api.spaces.compute(2);
    expect(view).toMatchObject({
      spaceId: 2,
      explicitGrants: true,
      effectiveGrants: [{ device: "server", instanceId: "work" }],
    });
  });

  it("updates Space compute grants with PUT /api/spaces/{id}/compute", async () => {
    const { server, api } = fakeApi();
    server.on("PUT", "/api/spaces/2/compute", (r) => json(200, { spaceId: 2, ...(r.body as object) }));
    const updated = await api.spaces.setCompute(2, {
      grants: [{ device: "server", instanceId: "personal" }],
      workerPolicies: {},
    });
    expect(updated.grants).toEqual([{ device: "server", instanceId: "personal" }]);
    expect(server.to("/api/spaces/2/compute")[0]).toMatchObject({ method: "PUT" });
  });

  it("patches a connection's Space bindings with PATCH /api/connections/{id}", async () => {
    const { server, api } = fakeApi();
    server.on("PATCH", "/api/connections/provider%3Aserver%3Apersonal", (r) =>
      json(200, slack("provider:server:personal", "personal", (r.body as { spaces: number[] }).spaces)),
    );
    const patched = await api.spaces.patchConnection("provider:server:personal", { spaces: [1, 2] });
    expect(patched.spaces).toEqual([1, 2]);
    expect(server.to("/api/connections/provider%3Aserver%3Apersonal")[0]).toMatchObject({
      method: "PATCH",
      body: { spaces: [1, 2] },
    });
  });

  it("patches and deletes a Space via /api/spaces/{id}", async () => {
    const { server, api } = fakeApi();
    server.on("PATCH", "/api/spaces/2", (r) =>
      json(200, { id: 2, name: (r.body as { name: string }).name, kind: "shared", personal: false, createdAt: "2026-12-25T10:00:00Z" }),
    );
    server.on("DELETE", "/api/spaces/2", () => new Response(null, { status: 204 }));
    const renamed = await api.spaces.patch(2, { name: "Renamed" });
    expect(renamed).toMatchObject({ id: 2, name: "Renamed", kind: "shared", personal: false });
    await api.spaces.delete(2);
    expect(server.to("/api/spaces/2").map((r) => ({ method: r.method, body: r.body }))).toEqual([
      { method: "PATCH", body: { name: "Renamed" } },
      { method: "DELETE", body: undefined },
    ]);
  });
});
